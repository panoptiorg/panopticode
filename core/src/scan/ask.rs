//! Answers questions about the results.
//!
//! This file has the questions about one service, and the parts that all answers share: words for people, source code,
//! what a change touches. `world` has the questions about all services together. Each answer is one Rust type: `--json`
//! prints it as it is, and the text is written from the same data.

use super::contract;
use super::language::{statement, Language};
use super::methods::{Entry, Methods};
use super::names;
use super::results::{
    folders_with, is_api, kind_of, plain_name, read_json, services, with_package, Level, Place,
    Route, ScanNote, Service, StartKind, Step, KINDS, METHODS, ROUTES,
};
use super::tool::TempFolder;
use super::{print, service, version, wires, world, AskArgs, NO_RESULT, WRONG_ARGUMENTS};
use anyhow::{bail, ensure, Context as _, Result};
use rayon::prelude::*;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::LazyLock;

#[derive(clap::Subcommand, Clone, Debug)]
pub enum Question {
    /// Where does data come into a service? API methods, HTTP handlers, messages, headers
    Starts { service: String },
    /// Where does the data of an API method go, inside of its service?
    Api {
        service: String,
        /// A name from `ask starts`: `CreateOrder`, `GET /users/:id`, `src/users.ts:create`
        method: String,
    },
    /// Which API methods bring data to a line?
    Place {
        service: String,
        /// The end of the path is enough. Without a line: all lines of the file
        #[arg(value_name = "FILE:LINE")]
        line: String,
    },
    /// Why does the data of a method arrive at a line? Prints each step, also of routes with a guess
    Why {
        service: String,
        /// A name from `ask starts`: `CreateOrder`, `GET /users/:id`, `src/users.ts:create`
        method: String,
        #[arg(value_name = "FILE:LINE")]
        line: String,
    },
    /// Which routes go through the functions that a change touches? Needs --repo
    Change {
        service: String,
        /// `main..HEAD`, `main...HEAD` (from the common ancestor on), or one commit
        #[arg(value_name = "BASE..HEAD")]
        change: String,
    },
    /// Where does the data of an API method go, through all services?
    From {
        service: String,
        /// A name from `ask starts`: `CreateOrder`, `GET /users/:id`, `src/users.ts:create`
        method: String,
        /// Only this field of the request
        field: Option<String>,
    },
    /// Which API methods, of which services, bring data to a line?
    Into {
        service: String,
        #[arg(value_name = "FILE:LINE")]
        line: String,
    },
    /// Each step from an API method of one service to a line of another service, also with a guess
    Path {
        service: String,
        /// A name from `ask starts`: `CreateOrder`, `GET /users/:id`, `src/users.ts:create`
        method: String,
        to_service: String,
        #[arg(value_name = "FILE:LINE")]
        line: String,
    },
    /// Each route that crosses a border between services and ends at this kind of place
    Borders {
        /// Several kinds give one answer for each. The results are read only once
        #[arg(value_name = "KIND", default_value = "log")]
        ends: Vec<String>,
    },
}

/// Answers the question. Gives the exit code.
pub fn run(a: &AskArgs) -> Result<i32> {
    match answer(a) {
        Err(e) if e.is::<WrongArgument>() => {
            eprintln!("error: {e}");
            Ok(WRONG_ARGUMENTS)
        }
        done => done,
    }
}

/// An argument that has no meaning here, for example a kind of place that does not exist.
#[derive(Debug)]
pub struct WrongArgument(pub String);

impl std::fmt::Display for WrongArgument {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for WrongArgument {}

fn answer(a: &AskArgs) -> Result<i32> {
    let options = Options::new(a);
    if a.kinds.is_some() {
        let instead = match &a.question {
            Question::Borders { .. } => {
                "The kind is the argument of this question: `ask borders sql`"
            }
            Question::Into { .. } | Question::Path { .. } => "This question is about one line",
            _ => "",
        };
        if !instead.is_empty() {
            return Err(WrongArgument(format!("--kinds does not work here. {instead}")).into());
        }
    }
    let service = match &a.question {
        Question::Starts { service }
        | Question::Api { service, .. }
        | Question::Place { service, .. }
        | Question::Why { service, .. }
        | Question::Change { service, .. }
        | Question::From { service, .. }
        | Question::Into { service, .. } => Some(service),
        Question::Path {
            service,
            to_service,
            ..
        } => {
            if !has_result(&a.at.results, to_service)? {
                return Ok(NO_RESULT);
            }
            Some(service)
        }
        Question::Borders { .. } => None,
    };
    if let Some(service) = service {
        if !has_result(&a.at.results, service)? {
            return Ok(NO_RESULT);
        }
    }
    match &a.question {
        Question::Starts { service } => Asked::new(a, service)?.starts(&options)?.print(&options),
        Question::Api { service, method } => Asked::new(a, service)?
            .api(method, &options)?
            .print(&options),
        Question::Place { service, line } => Asked::new(a, service)?
            .place(line, &options)?
            .print(&options),
        Question::Why {
            service,
            method,
            line,
        } => {
            let options = Options {
                steps: true,
                guesses: true,
                ..options
            };
            Asked::new(a, service)?
                .why(method, line, &options)?
                .print(&options)
        }
        Question::Change { service, change } => Asked::new(a, service)?
            .change(change, &options)?
            .print(&options),
        Question::From {
            service,
            method,
            field,
        } => world::from(a, &options, service, method, field.as_deref())?.print(&options),
        Question::Into { service, line } => world::into(a, service, line)?.print(&options),
        Question::Path {
            service,
            method,
            to_service,
            line,
        } => world::path(a, service, method, to_service, line)?.print(&options),
        Question::Borders { ends } => world::borders(a, &options, ends),
    }
}

/// How an answer is printed.
#[derive(Clone)]
pub struct Options {
    pub json: bool,
    pub guesses: bool,
    pub steps: bool,
    pub code: bool,
    pub most: usize,
    /// `None`: all kinds of places
    pub kinds: Option<BTreeSet<String>>,
}

impl Options {
    fn new(a: &AskArgs) -> Options {
        let kinds = a.kinds.as_ref().map(|kinds| {
            let names = kinds
                .split(',')
                .map(str::trim)
                .filter(|kind| !kind.is_empty());
            names.map(str::to_string).collect()
        });
        Options {
            json: a.json,
            guesses: a.guesses,
            steps: a.steps,
            code: a.code,
            most: a.max,
            kinds,
        }
    }

    pub fn wants(&self, kind: &str) -> bool {
        self.kinds.as_ref().is_none_or(|kinds| kinds.contains(kind))
    }

    /// A wrong word after `--kinds` gives an error, not an empty answer.
    pub fn check_kinds(&self, known: &BTreeSet<String>) -> Result<()> {
        for kind in self.kinds.iter().flatten() {
            check_kind(kind, known)?;
        }
        Ok(())
    }
}

/// `also`: the kinds that the rules of the scans name.
pub fn check_kind(kind: &str, also: &BTreeSet<String>) -> Result<()> {
    if KINDS.contains(&kind) || also.contains(kind) {
        return Ok(());
    }
    let known: BTreeSet<&str> = KINDS
        .into_iter()
        .chain(also.iter().map(String::as_str))
        .collect();
    Err(WrongArgument(format!(
        "there is no kind of place `{kind}`. Known kinds: {}",
        join(known)
    ))
    .into())
}

/// An answer: `--json` prints the data, else `text`.
pub trait Answer: Serialize {
    fn text(&self, options: &Options) -> String;

    fn print(&self, options: &Options) -> Result<i32> {
        use std::io::Write;
        let text = if options.json {
            serde_json::to_string_pretty(self)?
        } else {
            self.text(options)
        };
        match writeln!(std::io::stdout(), "{}", text.trim_end()) {
            // the reader has enough, for example `| head`
            Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => Err(e.into()),
            _ => Ok(0),
        }
    }
}

/// Is there a result of the service? Says what is wrong when there is none.
fn has_result(results: &Path, service: &str) -> Result<bool> {
    let folder = results.join(service);
    if folder.join(ROUTES).is_file() {
        if folder.join(METHODS).is_file() {
            return Ok(true);
        }
        eprintln!(
            "The result of the service `{service}` is not complete: {METHODS} is missing. Scan the service again."
        );
        return Ok(false);
    }
    let names = services(results)?;
    if folder.is_dir() && !service.is_empty() {
        eprintln!(
            "The service `{service}` has no result: its scan did not finish. Nothing is known about it. This does not \
             mean that it has no routes."
        );
        return Ok(false);
    }
    let near = near_names(service, &names);
    bail!(
        "{} has no results of a service `{service}`. {}. It has {} services",
        results.display(),
        similar(&near),
        names.len()
    );
}

// ---- words

/// The kind of a place in words.
pub fn word(kind: &str) -> &str {
    match kind {
        "log" => "log line",
        "sql" => "text of an SQL statement",
        "queue" => "message in a queue",
        "http" => "address of an HTTP request",
        "http_data" => "headers or body of an HTTP request",
        "file" => "path of a file",
        "file_data" => "content of a file",
        "cache" => "cache",
        "exec" => "command",
        "html" => "HTML of a page",
        "redirect" => "address of a redirect",
        "search" => "search request",
        "database" => "value for the database",
        "call" => "request to another service",
        other => other,
    }
}

/// A path in a module cache without the folder of this cache.
pub fn short_path(file: &str) -> String {
    static LIBRARY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^/.*/([^/]+@v)").unwrap());
    LIBRARY.replace(file, "library $1").into_owned()
}

/// A text of the engine without the folders of the packages. The address in a contract stays: `POST /users/{}`.
pub fn tidy(text: &str) -> String {
    // the first part of `@nestjs/common` is no folder
    static FOLDERS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"((?:^|[\s(])@[\w.-]+/[\w.-]+)|(^|[^\w./-])(?:[\w.-]+/)+").unwrap()
    });
    static MODULES: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?:/[\w.-]+)+/([\w.-]+@v)").unwrap());
    let text = names::without_folders(text);
    let text = MODULES.replace_all(&text, "$1");
    FOLDERS.replace_all(&text, "$1$2").into_owned()
}

pub fn first_letters(text: &str, most: usize) -> &str {
    text.char_indices()
        .nth(most)
        .map_or(text, |(end, _)| &text[..end])
}

pub fn join<T: AsRef<str>>(parts: impl IntoIterator<Item = T>) -> String {
    let mut out = String::new();
    for part in parts {
        if !out.is_empty() {
            out.push_str(", ");
        }
        out.push_str(part.as_ref());
    }
    out
}

/// The first names, and a mark when there are more.
pub fn some_of(names: &[&str], most: usize) -> String {
    let more = if names.len() > most { " …" } else { "" };
    format!("{}{more}", join(names.iter().take(most)))
}

pub fn count(number: usize, one: &str, more: &str) -> String {
    format!("{number} {}", if number == 1 { one } else { more })
}

/// Names that are like a name that does not exist: they contain it, or have many letters in the same order.
pub fn near_names(wanted: &str, names: &[String]) -> Vec<String> {
    const MOST: usize = 8;
    let wanted = wanted.to_lowercase();
    let contain = names
        .iter()
        .filter(|n| !wanted.is_empty() && n.to_lowercase().contains(&wanted));
    let contain: Vec<String> = contain.take(MOST).cloned().collect();
    if !contain.is_empty() {
        return contain;
    }
    let letters: Vec<char> = wanted.chars().collect();
    let mut close: Vec<(f64, &String)> = names
        .iter()
        .map(|n| {
            (
                similarity(&letters, &n.to_lowercase().chars().collect::<Vec<_>>()),
                n,
            )
        })
        .filter(|(score, _)| *score >= 0.5)
        .collect();
    close.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    close
        .into_iter()
        .take(MOST)
        .map(|(_, n)| n.clone())
        .collect()
}

/// The part of the letters that two names share in the same order, from 0 to 1.
fn similarity(a: &[char], b: &[char]) -> f64 {
    let all = a.len() + b.len();
    if all == 0 {
        return 1.0;
    }
    2.0 * shared_letters(a, b) as f64 / all as f64
}

/// The longest common part, and the same again on both sides of it.
fn shared_letters(a: &[char], b: &[char]) -> usize {
    let (mut best, mut at_a, mut at_b) = (0, 0, 0);
    for i in 0..a.len() {
        for j in 0..b.len() {
            let length = a[i..]
                .iter()
                .zip(&b[j..])
                .take_while(|(x, y)| x == y)
                .count();
            if length > best {
                (best, at_a, at_b) = (length, i, j);
            }
        }
    }
    if best == 0 {
        return 0;
    }
    best + shared_letters(&a[..at_a], &b[..at_b])
        + shared_letters(&a[at_a + best..], &b[at_b + best..])
}

pub fn similar(names: &[String]) -> String {
    let names = if names.is_empty() {
        "none".to_string()
    } else {
        join(names)
    };
    format!("Similar names: {names}")
}

/// A line of code as a person writes it: the end of the path is enough, and the line can be missing.
pub struct Spot {
    file: String,
    line: Option<u32>,
}

impl Spot {
    pub fn parse(text: &str) -> Result<Spot> {
        let (file, line) = match text.rsplit_once(':') {
            Some((file, line)) => match line.parse() {
                Ok(line) => (file, Some(line)),
                Err(_) => bail!("`{text}` is no place in the code: write FILE:LINE, for example app/server.go:42 or src/server.ts:42"),
            },
            None => (text, None),
        };
        let file = file.strip_prefix("library ").unwrap_or(file);
        let file = file.strip_prefix("./").unwrap_or(file);
        ensure!(
            !file.is_empty(),
            "`{text}` has no name of a file: write FILE:LINE"
        );
        Ok(Spot {
            file: file.to_string(),
            line,
        })
    }

    pub fn is_in_file(&self, place: &Place) -> bool {
        let before = place.file.strip_suffix(&self.file);
        before.is_some_and(|before| before.is_empty() || before.ends_with('/'))
    }

    pub fn is_at(&self, place: &Place) -> bool {
        self.line.is_none_or(|line| line == place.line) && self.is_in_file(place)
    }

    /// Says which lines of the file have a route, when the line has none. `ends`: all places with a route.
    pub fn other_lines<'a>(&self, ends: impl Iterator<Item = &'a Place>) -> String {
        const MOST: usize = 8;
        let in_file: BTreeSet<&Place> = ends.filter(|place| self.is_in_file(place)).collect();
        if in_file.is_empty() {
            return format!("No route ends in a file `{}`.", self.file);
        }
        let shown = in_file
            .iter()
            .take(MOST)
            .map(|p| format!("`{}:{}`", short_path(&p.file), p.line));
        let more = if in_file.len() > MOST { " …" } else { "" };
        format!(
            "No route ends at this line. Other lines of this file have one: {}{more}",
            join(shown)
        )
    }
}

// ---- the other services of the results folder

/// A method of a service that has a contract.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Server {
    pub service: String,
    pub function: String,
    #[serde(flatten)]
    pub place: Place,
}

/// Contract -> the methods of the results folder that have it.
pub struct Servers(HashMap<String, Vec<Server>>);

/// The part of `methods.json` that says what a service offers.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Offered {
    entries: Vec<Entry>,
}

impl Servers {
    fn load(results: &Path) -> Result<Servers> {
        // a service without routes still answers calls
        let names = folders_with(results, METHODS)?;
        let read = |name: &String| read_json::<Offered>(&results.join(name).join(METHODS));
        let offered: Vec<Offered> = names.par_iter().map(read).collect::<Result<_>>()?;
        let mut servers: HashMap<String, Vec<Server>> = HashMap::new();
        for (service, offered) in names.iter().zip(offered) {
            for e in offered
                .entries
                .into_iter()
                .filter(|e| !e.contract.is_empty())
            {
                servers.entry(e.contract).or_default().push(Server {
                    service: service.clone(),
                    function: e.func,
                    place: Place {
                        file: e.file,
                        line: e.line,
                    },
                });
            }
        }
        Ok(Servers(servers))
    }

    pub fn of(&self, contract: &str) -> &[Server] {
        self.0.get(contract).map_or(&[], Vec::as_slice)
    }
}

// ---- source code

/// The git repository of a service, or a folder with its files.
pub struct Repository {
    pub folder: PathBuf,
    is_git: bool,
}

impl Repository {
    /// `repo` is the repository of the service, or a folder with one checkout for each service.
    pub fn open(repo: &Path, service: &str) -> Result<Repository> {
        ensure!(
            repo.is_dir(),
            "--repo {}: there is no such folder",
            repo.display()
        );
        let of_service = repo.join(service);
        let folder = if !repo.join(".git").exists() && of_service.is_dir() {
            of_service
        } else {
            repo.to_path_buf()
        };
        let mut repository = Repository {
            folder,
            is_git: false,
        };
        // git names files from the root of the repository, also when the service is only a part of it
        if let Ok(root) = repository.git(&["rev-parse", "--show-toplevel"]) {
            repository.folder = PathBuf::from(root.trim_end_matches('\n'));
            repository.is_git = true;
        }
        Ok(repository)
    }

    pub fn git(&self, arguments: &[&str]) -> Result<String> {
        let done = version::run_git(
            version::git(&self.folder).args(arguments),
            &TempFolder::new()?,
        )
        .context("`git` does not work: is it installed?")?;
        ensure!(
            done.ok(),
            "git {} failed in {}: {}",
            arguments[0],
            self.folder.display(),
            done.errors.trim()
        );
        Ok(done.text)
    }

    /// The full name of a commit.
    pub fn commit(&self, name: &str) -> Result<String> {
        ensure!(!name.starts_with('-'), "`{name}` is no name of a commit");
        let full = self.git(&[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{name}^{{commit}}"),
        ]);
        let full = full.map_err(|_| {
            anyhow::anyhow!(
                "the repository {} has no commit `{name}`",
                self.folder.display()
            )
        })?;
        Ok(full.trim().to_string())
    }
}

/// The path of a file from the folder of a service on. Both start at the root of the repository; the folder has a `/`
/// at its end, or is empty. A file outside of the folder gets `../`.
pub fn from_folder(folder: &str, path: &str) -> String {
    let mut base = folder;
    let mut up = String::new();
    loop {
        if let Some(inside) = path.strip_prefix(base) {
            return format!("{up}{inside}");
        }
        up.push_str("../");
        let parent = base.trim_end_matches('/').rfind('/');
        base = parent.map_or("", |slash| &base[..=slash]);
    }
}

/// The other way round: the path from the root of the repository on. A full path stays as it is.
pub fn from_root(folder: &str, file: &str) -> String {
    if file.starts_with('/') {
        return file.to_string();
    }
    let (mut base, mut file) = (folder, file);
    while let Some(rest) = file.strip_prefix("../") {
        let parent = base.trim_end_matches('/').rfind('/');
        base = parent.map_or("", |slash| &base[..=slash]);
        file = rest;
    }
    format!("{base}{file}")
}

/// Reads the source files of one version of a service.
pub struct Code {
    repository: Repository,
    pub language: Language,
    /// The folder of the service in the repository: the files of the results start there
    subfolder: String,
    /// `None`: the files as they are now
    commit: Option<String>,
    /// What a reader must know about this version
    pub note: Option<String>,
    files: RefCell<HashMap<(Option<String>, String), Rc<Vec<String>>>>,
}

impl Code {
    pub fn open(repo: Option<&Path>, service: &str, scan: &ScanNote) -> Result<Code> {
        let Some(repo) = repo else {
            bail!("this needs the source code: give the git repository of the service with --repo FOLDER");
        };
        let repository = Repository::open(repo, service)?;
        let known = if scan.commit.is_empty() || scan.changed {
            None
        } else {
            repository.commit(&scan.commit).ok()
        };
        let note = (known.is_none()).then(|| {
            let why = if scan.commit.is_empty() {
                "The result has no commit".to_string()
            } else if scan.changed {
                "The scan read files with changes that are not in a commit".to_string()
            } else {
                format!(
                    "The repository has no commit {}",
                    first_letters(&scan.commit, 12)
                )
            };
            format!(
                "{why}. The code is from the files as they are now: the lines can be different."
            )
        });
        Ok(Code {
            commit: known,
            note,
            ..Code::of_version(repository, scan.language, &scan.folder, None)
        })
    }

    /// One version of the service in the folder `subfolder` of the repository. No commit: the files as they are now.
    pub fn of_version(
        repository: Repository,
        language: Language,
        subfolder: &str,
        commit: Option<String>,
    ) -> Code {
        Code {
            repository,
            language,
            subfolder: subfolder.to_string(),
            commit,
            note: None,
            files: RefCell::default(),
        }
    }

    /// The lines of a file in the version of the results. Empty when there is no such file.
    fn lines(&self, file: &str) -> Rc<Vec<String>> {
        self.lines_at(self.commit.as_deref(), file)
    }

    fn lines_at(&self, commit: Option<&str>, file: &str) -> Rc<Vec<String>> {
        let key = (commit.map(str::to_string), file.to_string());
        if let Some(lines) = self.files.borrow().get(&key) {
            return lines.clone();
        }
        let text = match commit {
            // a file of a library has a full path
            Some(commit) if !file.starts_with('/') => self
                .repository
                .git(&[
                    "show",
                    &format!("{commit}:{}", from_root(&self.subfolder, file)),
                ])
                .ok(),
            _ => self.read_file(file),
        };
        let lines = text.map_or_else(Vec::new, |text| {
            text.split('\n').map(str::to_string).collect()
        });
        let lines = Rc::new(lines);
        self.files.borrow_mut().insert(key, lines.clone());
        lines
    }

    fn read_file(&self, file: &str) -> Option<String> {
        let path = Path::new(file);
        // the results can come from another machine: a path must not lead out of the repository
        let inside = from_root(&self.subfolder, file);
        let leaves = |part| part == Component::ParentDir;
        if !self.language.is_source(file) || Path::new(&inside).components().any(leaves) {
            return None;
        }
        let root = &self.repository.folder;
        let in_repository = root.join(from_root(&self.subfolder, file));
        // without git, the folder can be the one of the service itself
        let bytes = std::fs::read(in_repository).or_else(|e| match self.repository.is_git {
            true => Err(e),
            false => std::fs::read(root.join(path)),
        });
        let bytes = bytes.ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// The statement that starts at this line, at most four lines.
    pub fn statement(&self, file: &str, line: u32) -> String {
        statement(&self.lines(file), line)
    }

    /// The conditions around a line, from the outside to the inside.
    pub fn conditions(&self, file: &str, line: u32) -> Vec<String> {
        self.language.conditions(&self.lines(file), line)
    }
}

// ---- what a change touches

/// The functions that a change touches.
#[derive(Debug, Default)]
pub struct Changes {
    /// (file, function) -> changed lines of the new version (first, last)
    pub functions: BTreeMap<(String, String), Vec<(u32, u32)>>,
    /// The changed statements outside of all functions with a name, for example a handler that the code gives to a web
    /// framework: (file, first line, last line) in the new version. The functions in them have no name to find them by
    pub statements: Vec<(String, u32, u32)>,
    /// Old path -> new path of the moved files
    pub renamed: BTreeMap<String, String>,
    /// Number of changed files with source code
    pub files: usize,
}

impl Changes {
    /// Does the way of a finding go through the changed code? `is_new`: the lines of the service are those of the new
    /// version.
    pub fn touches(&self, service: &Service, finding: usize, is_new: bool) -> bool {
        let functions = service.functions(finding);
        let mut in_functions = functions.iter();
        if in_functions.any(|(file, name)| self.has_function(file, name)) {
            return true;
        }
        let in_statement = |place: &Place| {
            let mut statements = self.statements.iter();
            statements.any(|(file, first, last)| {
                *file == place.file && (*first..=*last).contains(&place.line)
            })
        };
        is_new && service.lines(finding).iter().any(in_statement)
    }

    /// The function, or the one around it: `save.done` is inside of `save`.
    fn has_function(&self, file: &str, name: &str) -> bool {
        let ends = name.match_indices(['.', '$', '#']).map(|(at, _)| at);
        let mut around = std::iter::once(name.len()).chain(ends);
        around.any(|end| {
            let key = (file.to_string(), name[..end].to_string());
            self.functions.contains_key(&key)
        })
    }

    pub fn has_line(&self, place: &Place) -> bool {
        let in_file = self
            .functions
            .iter()
            .filter(|((file, _), _)| *file == place.file);
        in_file
            .flat_map(|(_, lines)| lines)
            .any(|(first, last)| (*first..=*last).contains(&place.line))
    }
}

/// `2 Go files`.
pub fn count_files(number: usize, language: Language) -> String {
    let name = language.name();
    count(number, &format!("{name} file"), &format!("{name} files"))
}

/// The changed parts of the new files in a diff without context lines: (file, first line, number of lines).
fn changed_parts(diff: &str) -> Vec<(String, u32, u32)> {
    static PART: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^@@ -\d+(?:,(\d+))? \+(\d+)(?:,(\d+))? @@").unwrap());
    let mut parts = Vec::new();
    let mut file = None;
    let mut lines = diff.lines();
    while let Some(line) = lines.next() {
        if let Some(name) = line.strip_prefix("+++ ") {
            // a deleted file has the name /dev/null
            file = name
                .strip_prefix("b/")
                .map(|name| name.trim_end_matches('\t').to_string());
        } else if let Some(m) = PART.captures(line) {
            let number = |group: usize, missing: u32| {
                m.get(group)
                    .map_or(Some(missing), |n| n.as_str().parse().ok())
            };
            let (Some(old), Some(first), Some(new)) = (number(1, 1), number(2, 0), number(3, 1))
            else {
                continue;
            };
            // the text of the part can look like a header
            for _ in 0..old + new {
                lines.next();
            }
            if let Some(file) = &file {
                parts.push((file.clone(), first, new));
            }
        }
    }
    parts
}

/// The moved files of a diff: old path, new path.
fn renamed_files(diff: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut old = None;
    // a line of code in a diff begins with a mark, and never with one of these words
    for line in diff.lines() {
        if let Some(path) = line.strip_prefix("rename from ") {
            old = Some(path.to_string());
        } else if let Some(path) = line.strip_prefix("rename to ") {
            found.extend(old.take().map(|old| (old, path.to_string())));
        }
    }
    found
}

/// The two versions of a change: `a..b`, `a...b` or one commit. An empty side is HEAD.
fn versions(repository: &Repository, change: &str) -> Result<(String, String)> {
    let commit = |name: &str| repository.commit(if name.is_empty() { "HEAD" } else { name });
    if let Some((base, head)) = change.split_once("...") {
        let (base, head) = (commit(base)?, commit(head)?);
        let common = repository.git(&["merge-base", &base, &head]);
        let common = common
            .with_context(|| format!("the two sides of `{change}` have no common ancestor"))?;
        return Ok((common.trim().to_string(), head));
    }
    if let Some((base, head)) = change.split_once("..") {
        return Ok((commit(base)?, commit(head)?));
    }
    ensure!(
        !change.is_empty(),
        "the change is empty: write BASE..HEAD, or one commit"
    );
    let head = commit(change)?;
    let base = commit(&format!("{head}^1"));
    Ok((
        base.with_context(|| {
            format!("`{change}` is the first commit: there is nothing to compare")
        })?,
        head,
    ))
}

/// What changed from the commit `base` to the commit `head`, or to the files as they are now. `outside`: names of files
/// that are not in the folder of the service, and that count too. The other files of the repository belong to other
/// services.
pub fn changes(
    code: &Code,
    base: &str,
    head: Option<&str>,
    outside: &BTreeSet<&str>,
) -> Result<Changes> {
    // neither the settings of the user nor the attributes of the repository must change the form of the diff
    let mut arguments = vec![
        "-c",
        "core.quotePath=false",
        "diff",
        "-U0",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--text",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "-M",
        base,
    ];
    arguments.extend(head);
    arguments.push("--");
    arguments.extend(code.language.source_files());
    let diff = code.repository.git(&arguments)?;
    let mut parts = changed_parts(&diff);
    let renamed = renamed_files(&diff).into_iter();
    let renamed = renamed.map(|(old, new)| {
        let path = |path: &str| from_folder(&code.subfolder, path);
        (path(&old), path(&new))
    });
    if head.is_none() {
        // git does not compare a file that nobody added yet
        let mut new = vec!["ls-files", "--others", "--exclude-standard", "-z", "--"];
        new.extend(code.language.source_files());
        let new = code.repository.git(&new)?;
        let new = new.split('\0').filter(|file| !file.is_empty());
        parts.extend(new.map(|file| (file.to_string(), 1, u32::MAX)));
    }
    let mut found = Changes {
        renamed: renamed.collect(),
        ..Changes::default()
    };
    let mut files = BTreeSet::new();
    for (path, first, length) in parts {
        let file = from_folder(&code.subfolder, &path);
        if !code.language.is_own_code(&path)
            || file.starts_with("../") && !outside.contains(file.as_str())
        {
            continue;
        }
        let lines = code.lines_at(head, &file);
        files.insert(file.clone());
        if code.language.is_generated(&lines[..lines.len().min(6)]) {
            continue;
        }
        // where lines are only removed, the functions on both sides of the gap can be the changed one
        let last = if length == 0 {
            first + 1
        } else {
            first.saturating_add(length - 1)
        };
        for (begin, end, name) in code.language.functions(&lines) {
            if first <= end && last >= begin {
                if name.is_empty() {
                    found.statements.push((file.clone(), begin, end));
                }
                let name = match name.is_empty() {
                    true => format!("line {begin}"),
                    false => name,
                };
                let changed = found.functions.entry((file.clone(), name)).or_default();
                if length > 0 {
                    changed.push((first.max(begin), last.min(end)));
                }
            }
        }
    }
    found.files = files.len();
    Ok(found)
}

// ---- the answers about one service

/// One route in an answer.
#[derive(Clone, Debug, Serialize)]
pub struct RouteView {
    pub level: Level,
    pub start: StartView,
    pub fields: Vec<FieldView>,
    pub end: EndView,
    /// The steps that the engine cannot prove
    pub guesses: Vec<String>,
    /// Only for the question `change`: does the route use a line that the change writes?
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uses_changed_line: Option<bool>,
    /// Only with `--code`: the conditions around the last step, from the outside to the inside
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub runs_only_when: Vec<String>,
    pub steps: Vec<StepView>,
}

/// Where the data comes in.
#[derive(Clone, Debug, Serialize)]
pub struct StartView {
    /// `api`, `http`, `handler`, `message` or `value`
    pub kind: &'static str,
    /// The method, the handler, the type of the message, or the library function
    pub name: String,
    pub function: String,
    #[serde(flatten)]
    pub place: Place,
    /// Key of the contract of an API method
    #[serde(skip_serializing_if = "String::is_empty")]
    pub contract: String,
    /// How a caller reaches a handler: `GET /users/{}`
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub addresses: Vec<String>,
}

/// A field of the request.
#[derive(Clone, Debug, Serialize)]
pub struct FieldView {
    pub name: String,
    pub level: Level,
}

/// Where the data goes.
#[derive(Clone, Debug, Serialize)]
pub struct EndView {
    pub kind: String,
    #[serde(flatten)]
    pub place: Place,
    /// The rule of the sink, or the called method and its field
    pub call: String,
    /// Only for a log: the data arrives as text, not only as a value
    #[serde(skip_serializing_if = "Option::is_none")]
    pub as_text: Option<bool>,
    /// Only for a call: key of the contract, and does a scanned service have this method?
    #[serde(skip_serializing_if = "String::is_empty")]
    pub contract: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scanned: Option<bool>,
}

/// One step of a route.
#[derive(Clone, Debug, Serialize)]
pub struct StepView {
    #[serde(flatten)]
    pub step: Step,
    /// Only with `--code`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// The other service whose answer or error text brings the value back
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answered_by: Option<Server>,
}

impl StepView {
    /// The lines of the text for this step.
    pub fn write(&self, out: &mut String, number: usize) {
        let what = tidy(&self.step.what);
        let what = first_letters(&what, 150);
        if self.step.line == 0 {
            let _ = writeln!(out, "   {number}. ({what})");
        } else {
            let (file, function) = (
                short_path(&self.step.file),
                with_package(&self.step.function),
            );
            let _ = writeln!(
                out,
                "   {number}. `{file}:{}` {function}: {what}",
                self.step.line
            );
        }
        if let Some(code) = &self.code {
            let _ = writeln!(out, "      > `{code}`");
        }
        if let Some(server) = &self.answered_by {
            let method = with_package(&server.function);
            let method = method.rsplit('.').next().unwrap_or("");
            let _ = writeln!(
                out,
                "      The value comes back in the answer or in the error text of `{}.{method}` (`{}`).",
                server.service, server.place
            );
        }
    }
}

/// The answer to `api`, `place`, `why` and `change`.
#[derive(Debug, Serialize)]
pub struct RoutesAnswer {
    pub question: String,
    pub service: String,
    /// The version of the code that was scanned
    pub commit: String,
    /// The scan read files with changes that are not in the commit
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub changed: bool,
    /// The methods that the question names
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub methods: Vec<MethodView>,
    /// Why the routes start at another function than the one of the question
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change: Option<ChangeView>,
    /// The routes without a guess
    pub strong: Vec<RouteView>,
    /// The routes with a guess. Empty without `--guesses`
    pub guesses: Vec<RouteView>,
    /// Number of all routes with a guess
    pub with_guess: usize,
    /// What is not in the answer
    pub notes: Vec<String>,
}

/// A start of routes that a question names.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct MethodView {
    pub function: String,
    pub kind: String,
    #[serde(flatten)]
    pub place: Place,
    /// How a caller reaches a handler: `GET /users/{}`
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub addresses: Vec<String>,
}

/// What the change of the question `change` touches.
#[derive(Debug, Serialize)]
pub struct ChangeView {
    pub base: String,
    pub head: String,
    #[serde(skip)]
    pub language: Language,
    /// Number of changed files with source code
    pub files: usize,
    pub functions: Vec<ChangedFunction>,
    /// Number of methods with a route through these functions
    pub methods: usize,
    /// Number of routes that use a changed line
    pub on_changed_lines: usize,
}

#[derive(Debug, Serialize)]
pub struct ChangedFunction {
    pub file: String,
    pub function: String,
}

/// The routes that a question about a method is about.
struct Chosen<'s> {
    routes: Vec<&'s Route>,
    methods: Vec<MethodView>,
    about: Option<String>,
}

fn start_view(r: &Route) -> MethodView {
    MethodView {
        function: r.method.clone(),
        kind: start_kind(r).to_string(),
        place: r.entry.clone(),
        addresses: r.addresses.clone(),
    }
}

/// One service, and what the answers need besides its results.
struct Asked {
    results: PathBuf,
    repo: Option<PathBuf>,
    service: Service,
    code: OnceCell<Code>,
    servers: OnceCell<Servers>,
}

impl Asked {
    fn new(a: &AskArgs, service: &str) -> Result<Asked> {
        let service = Service::load(&a.at.results, service)?;
        let asked = Asked {
            results: a.at.results.clone(),
            repo: a.repo.clone(),
            service,
            code: OnceCell::new(),
            servers: OnceCell::new(),
        };
        if a.code {
            asked.code()?;
        }
        Ok(asked)
    }

    fn code(&self) -> Result<&Code> {
        if let Some(code) = self.code.get() {
            return Ok(code);
        }
        let code = Code::open(self.repo.as_deref(), &self.service.name, &self.service.scan)?;
        Ok(self.code.get_or_init(|| code))
    }

    fn servers(&self) -> Result<&Servers> {
        if let Some(servers) = self.servers.get() {
            return Ok(servers);
        }
        let servers = Servers::load(&self.results)?;
        Ok(self.servers.get_or_init(|| servers))
    }

    /// All routes of the wanted kinds: first those of API methods.
    fn routes(&self, options: &Options) -> Result<Vec<&Route>> {
        let all = || self.service.routes.iter().chain(&self.service.others);
        let known = print::known_classes(std::slice::from_ref(&self.service));
        options.check_kinds(&known.iter().map(|c| kind_of(c).to_string()).collect())?;
        Ok(all().filter(|r| options.wants(&r.kind)).collect())
    }

    fn starts(&self, options: &Options) -> Result<StartsAnswer> {
        let mut counts: BTreeMap<(&'static str, String), (usize, usize)> = BTreeMap::new();
        for route in self.routes(options)? {
            let count = counts
                .entry((start_kind(route), start_words(route)))
                .or_default();
            *(if route.level.strong() {
                &mut count.0
            } else {
                &mut count.1
            }) += 1;
        }
        let entries = &self.service.methods.entries;
        let has_address = |e: &Entry| names::address(&e.contract).is_some();
        for entry in entries {
            let kind = match entry.kind.as_str() {
                kind if is_api(kind) && !entry.contract.is_empty() => "api",
                "http" => "http",
                _ if has_address(entry) => "handler",
                _ => continue,
            };
            let addresses = entries.iter().filter(|e| e.func == entry.func);
            let addresses = addresses.filter_map(|e| names::address(&e.contract));
            let addresses: Vec<String> = addresses.collect();
            let start = words_of_start(kind, "", &entry.func, &addresses);
            counts.entry((kind, start)).or_default();
        }
        let starts = counts.into_iter();
        let starts = starts.map(|((kind, start), (strong, guesses))| StartCount {
            kind,
            start,
            strong,
            guesses,
        });
        Ok(StartsAnswer {
            service: self.service.name.clone(),
            starts: starts.collect(),
            notes: service::missing(&self.service.name, &self.service.scan),
        })
    }

    fn api(&self, method: &str, options: &Options) -> Result<RoutesAnswer> {
        let chosen = self.choose(method, options)?;
        let question = format!("API method {method} of {}", self.service.name);
        let mut answer = self.answer(question, &chosen.routes, options)?;
        answer.methods = chosen.methods;
        answer.about = chosen.about;
        Ok(answer)
    }

    fn place(&self, line: &str, options: &Options) -> Result<RoutesAnswer> {
        let spot = Spot::parse(line)?;
        let all = self.routes(options)?;
        let routes: Vec<&Route> = all
            .iter()
            .copied()
            .filter(|r| spot.is_at(&r.place))
            .collect();
        let question = format!(
            "Which methods bring data to {line} of {}",
            self.service.name
        );
        let mut answer = self.answer(question, &routes, options)?;
        if routes.is_empty() {
            answer
                .notes
                .insert(0, spot.other_lines(all.iter().map(|r| &r.place)));
        }
        Ok(answer)
    }

    fn why(&self, method: &str, line: &str, options: &Options) -> Result<RoutesAnswer> {
        let spot = Spot::parse(line)?;
        let chosen = self.choose(method, options)?;
        let of_method = chosen.routes;
        let routes: Vec<&Route> = of_method
            .iter()
            .copied()
            .filter(|r| spot.is_at(&r.place))
            .collect();
        let question = format!("Route {method} -> {line} of {}", self.service.name);
        let mut answer = self.answer(question, &routes, options)?;
        if routes.is_empty() {
            let other = spot.other_lines(of_method.iter().map(|r| &r.place));
            answer
                .notes
                .insert(0, format!("About the routes of this method: {other}"));
        }
        answer.methods = chosen.methods;
        answer.about = chosen.about;
        Ok(answer)
    }

    fn change(&self, change: &str, options: &Options) -> Result<RoutesAnswer> {
        let code = self.code()?;
        ensure!(
            code.repository.is_git,
            "{} is no git repository",
            code.repository.folder.display()
        );
        let (base, head) = versions(&code.repository, change)?;
        let changes = changes(code, &base, Some(&head), &BTreeSet::new())?;
        let mut touched: Vec<(&Route, bool)> = Vec::new();
        for route in self.routes(options)? {
            if changes.touches(&self.service, route.finding, true) {
                let lines = self.service.lines(route.finding);
                touched.push((route, lines.iter().any(|line| changes.has_line(line))));
            }
        }
        touched.sort_by_key(|(route, on_changed_line)| (route.level, !on_changed_line));
        let routes: Vec<&Route> = touched.iter().map(|(route, _)| *route).collect();
        let mut answer = self.answer(
            format!("Change {change} of {}", self.service.name),
            &routes,
            options,
        )?;
        let marks = |strong: bool| {
            touched
                .iter()
                .filter(move |(route, _)| route.level.strong() == strong)
        };
        for (view, (_, mark)) in answer.strong.iter_mut().zip(marks(true)) {
            view.uses_changed_line = Some(*mark);
        }
        for (view, (_, mark)) in answer.guesses.iter_mut().zip(marks(false)) {
            view.uses_changed_line = Some(*mark);
        }
        if code.commit.as_deref() != Some(head.as_str()) {
            let scan = &self.service.scan;
            let scanned = match first_letters(&scan.commit, 12) {
                "" => "not known".to_string(),
                commit if scan.changed => format!("{commit} with changes that are not in it"),
                commit => commit.to_string(),
            };
            answer.notes.insert(
                0,
                format!(
                    "The scanned version is {scanned}, not the new version of the change: a changed line can have \
                     another number in it, and new routes are missing. `panopticode diff` scans both versions."
                ),
            );
        }
        let functions = changes.functions.keys().cloned();
        answer.change = Some(ChangeView {
            base,
            head,
            language: code.language,
            files: changes.files,
            functions: functions
                .map(|(file, function)| ChangedFunction { file, function })
                .collect(),
            methods: routes
                .iter()
                .map(|r| &r.method)
                .collect::<BTreeSet<_>>()
                .len(),
            on_changed_lines: touched.iter().filter(|(_, mark)| *mark).count(),
        });
        Ok(answer)
    }

    /// The routes of a method. A handler of a web framework often has no name, and only calls a function that has one:
    /// for the name of such a function, the answer has the routes that go through it.
    fn choose(&self, wanted: &str, options: &Options) -> Result<Chosen<'_>> {
        let mut routes = self.routes(options)?;
        let unknown = match self.find_methods(wanted) {
            Ok((name, methods)) => {
                routes.retain(|r| is_method_of(r, name));
                return Ok(Chosen {
                    routes,
                    methods,
                    about: None,
                });
            }
            Err(unknown) => unknown,
        };
        routes.retain(|r| self.goes_through(r, wanted));
        if routes.is_empty() {
            return Err(unknown);
        }
        let methods: BTreeSet<MethodView> = routes.iter().map(|r| start_view(r)).collect();
        Ok(Chosen {
            routes,
            methods: methods.into_iter().collect(),
            about: Some(format!(
                "No request comes in at `{wanted}` itself. These are the routes that go through it."
            )),
        })
    }

    fn goes_through(&self, route: &Route, wanted: &str) -> bool {
        let is_wanted = |function: &str| {
            names::in_file(function).is_some()
                && (is_name_of(wanted, function, "", None) || names::is_in_file(wanted, function))
        };
        let findings = route.fields.iter().map(|field| field.finding);
        let mut hops = findings.flat_map(|finding| self.service.hops_of(finding));
        hops.any(|hop| is_wanted(&hop.function))
    }

    /// The starts with this name: API methods and handlers, else messages and values that the code reads. Gives also
    /// their name without the service.
    fn find_methods<'w>(&self, wanted: &'w str) -> Result<(&'w str, Vec<MethodView>)> {
        let entries = &self.service.methods.entries;
        let methods = named(&self.service.name, wanted, |wanted| {
            let entries = entries.iter();
            let fit = entries.filter(|e| {
                is_name_of(wanted, &e.func, &e.contract, None)
                    || is_place_of(wanted, &e.func, &e.contract)
            });
            let view = |e: &Entry| MethodView {
                function: e.func.clone(),
                kind: e.kind.clone(),
                place: Place {
                    file: e.file.clone(),
                    line: e.line,
                },
                addresses: names::address(&e.contract).into_iter().collect(),
            };
            fit.map(view).collect::<BTreeSet<_>>()
        });
        let others = |wanted: &str| {
            let others = self.service.others.iter();
            let fit = others.filter(|r| is_method_of(r, wanted));
            fit.map(start_view).collect::<BTreeSet<_>>()
        };
        match methods.or_else(|| named(&self.service.name, wanted, others)) {
            Some((name, found)) => Ok((name, found.into_iter().collect())),
            None => bail!(
                "{}",
                no_method(&self.service.name, wanted, &self.service.methods)
            ),
        }
    }

    fn answer(
        &self,
        question: String,
        routes: &[&Route],
        options: &Options,
    ) -> Result<RoutesAnswer> {
        let (strong, guessed): (Vec<&Route>, Vec<&Route>) =
            routes.iter().partition(|r| r.level.strong());
        let with_guess = guessed.len();
        let view = |routes: Vec<&Route>| -> Result<Vec<RouteView>> {
            routes.into_iter().map(|r| self.view(r, options)).collect()
        };
        let mut notes = few_routes(&self.service);
        notes.extend(service::missing(&self.service.name, &self.service.scan));
        notes.extend(always(&self.service));
        if let Some(note) = self.code.get().and_then(|code| code.note.clone()) {
            notes.push(note);
        }
        notes.push(NO_PROOF.to_string());
        notes.push(format!(
            "A start that is no API method (an HTTP handler, a message, a header) shows the function that reads the \
             value. `panopticode ask starts {}` lists them.",
            self.service.name
        ));
        notes.push(
            "A request to another service ends at the border here. `panopticode ask from` follows it.".to_string(),
        );
        Ok(RoutesAnswer {
            question,
            service: self.service.name.clone(),
            commit: self.service.scan.commit.clone(),
            changed: self.service.scan.changed,
            methods: Vec::new(),
            about: None,
            change: None,
            strong: view(strong)?,
            guesses: view(if options.guesses { guessed } else { Vec::new() })?,
            with_guess,
            notes,
        })
    }

    fn view(&self, r: &Route, options: &Options) -> Result<RouteView> {
        let is_call = r.kind == "call";
        let code = if options.code { self.code.get() } else { None };
        let steps = self.steps(r.finding, code)?;
        let last = steps.iter().rev().find(|s| s.step.line != 0);
        let runs_only_when = match (code, last) {
            (Some(code), Some(last)) => code.conditions(&last.step.file, last.step.line),
            _ => Vec::new(),
        };
        let scanned = if is_call {
            let mut servers = self.servers()?.of(&r.to).iter();
            Some(servers.any(|server| server.service != self.service.name))
        } else {
            None
        };
        Ok(RouteView {
            level: r.level,
            start: StartView {
                kind: start_kind(r),
                name: r
                    .start
                    .as_ref()
                    .map_or_else(|| plain_name(&r.method), |(_, name)| name.clone()),
                function: r.method.clone(),
                place: r.entry.clone(),
                contract: r.contract.clone(),
                addresses: r.addresses.clone(),
            },
            fields: r
                .fields
                .iter()
                .map(|f| FieldView {
                    name: f.name.clone(),
                    level: f.level,
                })
                .collect(),
            end: EndView {
                kind: r.kind.clone(),
                place: r.place.clone(),
                call: r.call.clone(),
                as_text: (r.kind == "log").then_some(r.text),
                contract: r.to.clone(),
                scanned,
            },
            guesses: self.service.findings[r.finding].guesses.clone(),
            uses_changed_line: None,
            runs_only_when,
            steps,
        })
    }

    fn steps(&self, finding: usize, code: Option<&Code>) -> Result<Vec<StepView>> {
        let mut views = Vec::new();
        for step in self.service.steps(finding) {
            let answered_by = match &step.answer_of {
                Some(contract) => answered(&self.service, contract, self.servers()?),
                None => None,
            };
            views.push(step_view(step, code, answered_by));
        }
        Ok(views)
    }
}

/// The places that get each whole request: an interceptor runs before each method.
pub fn always(service: &Service) -> Option<String> {
    const MOST: usize = 4;
    if service.always.is_empty() {
        return None;
    }
    let places = service.always.iter().take(MOST);
    let places =
        places.map(|(kind, p)| format!("{} `{}:{}`", word(kind), short_path(&p.file), p.line));
    Some(format!(
        "Each gRPC request of {} also goes there as a whole, because of an interceptor: {}. The routes do not repeat \
         it for each field.",
        service.name,
        join(places)
    ))
}

pub fn step_view(step: Step, code: Option<&Code>, answered_by: Option<Server>) -> StepView {
    let line = code
        .filter(|_| step.line != 0)
        .map(|code| code.statement(&step.file, step.line));
    StepView {
        code: line.filter(|line| !line.is_empty()),
        answered_by,
        step,
    }
}

/// The other service whose answer (or error text) brings the value back from a call of the contract.
pub fn answered(service: &Service, contract: &str, servers: &Servers) -> Option<Server> {
    servers
        .of(&contract::key(contract))
        .iter()
        .find(|s| s.service != service.name)
        .cloned()
}

pub fn load_servers(results: &Path) -> Result<Servers> {
    Servers::load(results)
}

const NO_PROOF: &str =
    "A route that is missing here can still exist: this answer is no proof that there is none. \
    Data that waits in a database, or that goes into rules that are data (a rule engine), is lost.";

/// The message for a method that the service does not have.
pub fn no_method(service: &str, wanted: &str, methods: &Methods) -> String {
    let is_known = |e: &&Entry| !e.contract.is_empty() || names::in_file(&e.func).is_some();
    let entries = || methods.entries.iter().filter(is_known);
    // functions in two files can have the same name
    let functions: BTreeSet<String> = entries()
        .map(|e| match names::in_file(&e.func) {
            Some(_) => e.func.clone(),
            None => plain_name(&e.func),
        })
        .collect();
    let known: BTreeSet<String> = entries().map(name_to_ask).collect();
    let known: Vec<String> = known.into_iter().collect();
    let near = near_names(last_part(asked_name(wanted)), &known);
    let list = match functions.iter().any(|f| names::in_file(f).is_some()) {
        true => format!(". `panopticode ask starts {service}` lists them"),
        false => String::new(),
    };
    format!(
        "{service} has no API method `{wanted}`. {}. It has {}{list}",
        similar(&near),
        count(functions.len(), "method", "methods")
    )
}

/// The short name of an entry. A function without a name has only its address.
fn name_to_ask(entry: &Entry) -> String {
    let address = names::address(&entry.contract);
    match address.filter(|_| names::is_nameless(&entry.func)) {
        Some(address) => address,
        None => last_part(&plain_name(&entry.func)).to_string(),
    }
}

/// `src/users.ts:create` -> `create`
fn asked_name(wanted: &str) -> &str {
    names::in_file(wanted).map_or(wanted, |(_, name)| name)
}

pub fn last_part(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

/// What `find` gives for a name of the user, and the name that fits. The answers write `<service>.<method>`, so the
/// name can also begin with the service. `None`: nothing fits.
pub fn named<'w, T>(
    service: &str,
    wanted: &'w str,
    find: impl Fn(&str) -> BTreeSet<T>,
) -> Option<(&'w str, BTreeSet<T>)> {
    let without_service = wanted.strip_prefix(service);
    let without_service = without_service.and_then(|name| name.strip_prefix('.'));
    let mut names = std::iter::once(wanted).chain(without_service);
    names.find_map(|name| Some((name, find(name))).filter(|(_, found)| !found.is_empty()))
}

/// The names that a user can write for a method: `Method`, `Type.Method`, `pkg.Type.Method`, the key of the contract,
/// and the full name of a gRPC method or its end after a point (`pkg.Service/Method`, `Service/Method`). Other contracts
/// also without their kind: `POST /users/{}`, `Mutation.createUser`, the name of a topic. In small letters, with a point in place of the `/`. The name of the function in the results is right only letter by letter.
pub fn names_of(function: &str, contract: &str) -> Vec<String> {
    let plain = in_points(&plain_name(function));
    let mut names = vec![last_part(&plain).to_string(), plain];
    names.push(in_points(&with_package(function)));
    // a part of the address `GET /users/{}` is no name: see `is_place_of`
    let is_address = names::address(contract).is_some_and(|address| address.contains('/'));
    let contract = in_points(contract);
    if !is_address && contract.contains('.') {
        let ends = contract.match_indices('.');
        names.extend(ends.map(|(at, _)| contract[at + 1..].to_string()));
    }
    if !is_address && !contract.is_empty() {
        if let Some((_, name)) = contract.split_once(':') {
            names.push(name.to_string());
        }
        names.push(contract);
    }
    names.push(function.to_string());
    names
}

pub fn in_points(name: &str) -> String {
    let name = name.trim_start_matches('/');
    name.replace('/', ".").to_lowercase()
}

/// Is `wanted` a name of this start? One of `names_of`, or the name of the message or library function (`start`).
pub fn is_name_of(wanted: &str, function: &str, contract: &str, start: Option<&str>) -> bool {
    if wanted.is_empty() {
        return function.is_empty();
    }
    if wanted == function || wanted == contract {
        return true;
    }
    let wanted = in_points(wanted);
    let start = start.map(|start| in_points(&with_package(start)));
    let by_start = start.is_some_and(|start| start == wanted || last_part(&start) == wanted);
    by_start || names_of(function, contract).contains(&wanted)
}

/// Is `wanted` the address of an entry, or the end of the path of its file with its name?
pub fn is_place_of(wanted: &str, function: &str, contract: &str) -> bool {
    let address = names::address(contract);
    address.is_some_and(|address| names::is_address(wanted, &address))
        || names::is_in_file(wanted, function)
}

fn is_method_of(r: &Route, wanted: &str) -> bool {
    let start = r.start.as_ref().map(|(_, name)| name.as_str());
    is_name_of(wanted, &r.method, &r.contract, start)
        || names::is_in_file(wanted, &r.method)
        || r.addresses.iter().any(|a| names::is_address(wanted, a))
}

/// The addresses of one function for a line of text.
pub fn some_addresses(addresses: &[String]) -> String {
    let addresses: Vec<&str> = addresses.iter().map(String::as_str).collect();
    some_of(&addresses, 3)
}

fn start_kind(r: &Route) -> &'static str {
    match &r.start {
        None => "api",
        Some((StartKind::Http, _)) => "http",
        Some((StartKind::Handler, _)) => "handler",
        Some((StartKind::Message, _)) => "message",
        Some((StartKind::Value, _)) => "value",
    }
}

/// The start of a route in words, without the fields.
pub fn start_words(r: &Route) -> String {
    let name = r.start.as_ref().map_or("", |(_, name)| name);
    words_of_start(start_kind(r), name, &r.method, &r.addresses)
}

fn words_of_start(kind: &str, name: &str, function: &str, addresses: &[String]) -> String {
    let (function, name) = (with_package(function), with_package(name));
    let address = match addresses {
        [] => String::new(),
        all => format!(" `{}`", some_addresses(all)),
    };
    match kind {
        "http" => format!("the HTTP request{address} of `{function}`"),
        "handler" => format!("the input{address} of `{function}`"),
        "message" => format!("the message `{name}`, read in `{function}`"),
        "value" => format!("the value of `{name}`, read in `{function}`"),
        _ => format!("`{function}`"),
    }
}

/// A warning when almost no method of a service has a route: then the engine loses the data early.
fn few_routes(s: &Service) -> Vec<String> {
    let entries = s
        .methods
        .entries
        .iter()
        .filter(|e| is_api(&e.kind) && !e.contract.is_empty());
    let methods: BTreeSet<&str> = entries.map(|e| e.contract.as_str()).collect();
    let with_route: BTreeSet<&str> = s.routes.iter().map(|r| r.contract.as_str()).collect();
    let with_route = with_route.intersection(&methods).count();
    if methods.len() < 20 || with_route * 10 >= methods.len() {
        return Vec::new();
    }
    vec![format!(
        "WARNING: only {with_route} of {} API methods of {} have a route. This is far less than usual: the engine \
         loses most of the data of this service. An empty answer means nothing here.",
        methods.len(),
        s.name
    )]
}

// ---- the text

/// The fields of a start in words. A start without a name of a field gives its whole input, or one value.
pub fn fields_of(fields: &[&str], start: &str, most: usize) -> String {
    let named = |name: &&str| !name.is_empty() && *name != wires::WHOLE;
    let fields: Vec<&str> = fields.iter().copied().filter(named).collect();
    if fields.is_empty() {
        return start.to_string();
    }
    let more = if fields.len() > most { " …" } else { "" };
    format!("`{}`{more} of {start}", join(fields.iter().take(most)))
}

impl RouteView {
    /// The start of the route in words: `field` of `method`.
    fn origin(&self, most: usize) -> String {
        let start = &self.start;
        let start = words_of_start(start.kind, &start.name, &start.function, &start.addresses);
        let fields: Vec<&str> = self.fields.iter().map(|f| f.name.as_str()).collect();
        fields_of(&fields, &start, most)
    }

    fn not_scanned(&self) -> &'static str {
        match self.end.scanned {
            Some(false) => "; no other scanned service has this method, so the route ends here",
            _ => "",
        }
    }

    /// The route in one line.
    fn write_line(&self, out: &mut String, number: usize) {
        let to = match self.end.kind.as_str() {
            "call" => format!("field of {}{}", self.end.call, self.not_scanned()),
            kind => {
                let form = match self.end.as_text {
                    Some(true) => " (text)",
                    Some(false) => " (value)",
                    None => "",
                };
                format!("{}{form}", word(kind))
            }
        };
        let steps = self.steps.iter().filter(|s| s.step.line != 0).count();
        let _ = write!(
            out,
            "{number}. {}: {} -> {to} `{}:{}`, {}",
            self.level.word(),
            self.origin(5),
            short_path(&self.end.place.file),
            self.end.place.line,
            count(steps, "step", "steps")
        );
        if self.uses_changed_line == Some(true) {
            out.push_str(", uses a changed line");
        }
        if let Some(condition) = self.runs_only_when.last() {
            let _ = write!(out, "; runs only when `{}`", first_letters(condition, 140));
        }
        out.push('\n');
        if let Some(guess) = self.guesses.first() {
            let more = match self.guesses.len() {
                1 => String::new(),
                all => format!(" (+{} more)", all - 1),
            };
            let _ = writeln!(out, "   guess: {}{more}", first_letters(&tidy(guess), 200));
        }
    }

    /// The route with all steps.
    fn write_steps(&self, out: &mut String, number: usize) {
        let form = match (self.end.kind.as_str(), self.end.as_text) {
            ("call", _) => format!(" ({}){}", self.end.call, self.not_scanned()),
            (_, Some(true)) => " (as text)".to_string(),
            (_, Some(false)) => " (as a value)".to_string(),
            _ => String::new(),
        };
        let _ = writeln!(
            out,
            "{number}. **{}** {} -> {} `{}:{}`{form}{}",
            self.level.word(),
            self.origin(6),
            word(&self.end.kind),
            short_path(&self.end.place.file),
            self.end.place.line,
            if self.uses_changed_line == Some(true) {
                ", uses a changed line"
            } else {
                ""
            }
        );
        for (number, step) in self.steps.iter().enumerate() {
            step.write(out, number + 1);
        }
        if !self.runs_only_when.is_empty() {
            let conditions: Vec<String> = self
                .runs_only_when
                .iter()
                .map(|c| format!("`{}`", first_letters(c, 160)))
                .collect();
            let _ = writeln!(
                out,
                "   The last step runs only here: {}",
                conditions.join(" -> ")
            );
        }
        if !self.guesses.is_empty() {
            out.push_str("   Check this first (the engine guessed it):\n");
            for guess in self.guesses.iter().take(4) {
                let _ = writeln!(out, "   - {}", first_letters(&tidy(guess), 260));
            }
        }
    }
}

impl Answer for RoutesAnswer {
    fn text(&self, options: &Options) -> String {
        let mut out = format!("# {}\n\n", self.question);
        if !self.methods.is_empty() {
            let methods = self.methods.iter().map(|m| {
                let kind = match m.addresses.as_slice() {
                    [] => m.kind.clone(),
                    // `message mail` and `page /blog` start with the kind
                    all if all[0].split(' ').next() == Some(&m.kind) => some_addresses(all),
                    all => format!("{} {}", m.kind, some_addresses(all)),
                };
                format!("{} ({kind}, `{}`)", with_package(&m.function), m.place)
            });
            let _ = writeln!(out, "Method: {}\n", methods.collect::<Vec<_>>().join("; "));
        }
        if let Some(about) = &self.about {
            let _ = writeln!(out, "{about}\n");
        }
        if let Some(change) = &self.change {
            let _ = writeln!(
                out,
                "Changed: {} in {}. {} a route through them.\n{} of the routes use a changed line.\n",
                count(change.functions.len(), "function", "functions"),
                count_files(change.files, change.language),
                count(change.methods, "method has", "methods have"),
                change.on_changed_lines
            );
        }
        let hidden = if self.with_guess > self.guesses.len() {
            " (use --guesses to see them)"
        } else {
            ""
        };
        let _ = writeln!(
            out,
            "**{}, {} with a guess{hidden}.**\n",
            count(self.strong.len(), "strong route", "strong routes"),
            self.with_guess
        );
        for (title, routes) in [
            (
                "Strong routes: each step is code or a known library",
                &self.strong,
            ),
            ("With a guess: check the guess first", &self.guesses),
        ] {
            if routes.is_empty() {
                continue;
            }
            let _ = writeln!(out, "## {title}\n");
            for (number, route) in routes.iter().take(options.most).enumerate() {
                if options.steps {
                    route.write_steps(&mut out, number + 1);
                } else {
                    route.write_line(&mut out, number + 1);
                }
            }
            write_more(&mut out, routes.len(), options.most);
            out.push('\n');
        }
        if !options.steps && !(self.strong.is_empty() && self.guesses.is_empty()) {
            let _ = writeln!(
                out,
                "All steps of one route: `panopticode ask why {} <method> <file:line>`\n",
                self.service
            );
        }
        write_notes(&mut out, &self.notes);
        out
    }
}

pub fn write_more(out: &mut String, all: usize, shown: usize) {
    if all > shown {
        let _ = writeln!(out, "… {} more, use --max", all - shown);
    }
}

pub fn write_notes(out: &mut String, notes: &[String]) {
    if notes.is_empty() {
        return;
    }
    out.push_str("## Not in this answer\n\n");
    for note in notes {
        let _ = writeln!(out, "- {note}");
    }
}

/// The answer to `starts`.
#[derive(Debug, Serialize)]
pub struct StartsAnswer {
    pub service: String,
    pub starts: Vec<StartCount>,
    pub notes: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct StartCount {
    /// `api`, `http`, `handler`, `message` or `value`
    pub kind: &'static str,
    /// The start in words
    pub start: String,
    /// Number of routes without a guess
    pub strong: usize,
    /// Number of routes with a guess
    pub guesses: usize,
}

impl Answer for StartsAnswer {
    fn text(&self, options: &Options) -> String {
        let mut out = String::new();
        for (kind, title) in [
            ("api", "API methods"),
            ("http", "HTTP handlers"),
            ("handler", "Other handlers"),
            (
                "message",
                "Messages that the code reads, and that are no part of an API request",
            ),
            (
                "value",
                "Values from a library function: raw messages of a queue, headers",
            ),
        ] {
            let mut starts: Vec<&StartCount> =
                self.starts.iter().filter(|s| s.kind == kind).collect();
            if starts.is_empty() {
                continue;
            }
            starts.sort_by_key(|s| (std::cmp::Reverse((s.strong, s.guesses)), &s.start));
            let _ = writeln!(out, "## {title}: {}\n", starts.len());
            for s in starts.iter().take(options.most) {
                let strong = count(s.strong, "strong route", "strong routes");
                let _ = writeln!(out, "- {}: {strong}, {} with a guess", s.start, s.guesses);
            }
            write_more(&mut out, starts.len(), options.most);
            out.push('\n');
        }
        if self.starts.is_empty() {
            let _ = writeln!(
                out,
                "No start of a route is known in {}. This is no proof that it has none.\n",
                self.service
            );
        }
        write_notes(&mut out, &self.notes);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_has_no_folders() {
        for (text, short) in [
            (
                "fetch to http:POST /users/{}/notes",
                "fetch to http:POST /users/{}/notes",
            ),
            ("call example.com/shop/app.save", "call app.save"),
            (
                "library /go/mod/a.com/lib@v1.2.0/log.go",
                "library lib@log.go",
            ),
            (
                "ends in @nestjs/common.Logger.warn",
                "ends in @nestjs/common.Logger.warn",
            ),
            (
                "call src/(app)/[id]/+page.svelte:Page.open",
                "call +page.svelte:Page.open",
            ),
        ] {
            assert_eq!(tidy(text), short);
        }
    }
}
