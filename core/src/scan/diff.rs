//! Compares the data flows of two versions of one service.
//!
//! A flow is one sentence: this field of the request of this method arrives there. For a log line, "there" is the log,
//! and for a request to another service it is the field of this request. For all other ends it is one exact place: the
//! text of a query, a queue, a file.
//!
//! - new: the field did not go there before the change
//! - gone: the field does not go there after the change
//! - moved: the same flow, at another place in the code
//! - other places: the field goes there before and after, but the number of places is not the same
//!
//! Lines move with each change, so a place has the name of its function and no line number.

use super::ask::{
    always, changes, count, count_files, fields_of, first_letters, join, short_path, start_words,
    tidy, word, Changes, Code, Repository,
};
use super::language::Language;
use super::names;
use super::print::{self, FailOn, Found, RouteJson};
use super::results::{
    plain_name, services, with_package, without_key, Place, Route, RouteField, Service, StartKind,
    Step, ROUTES, SCAN,
};
use super::service::{self, End, Outcome, Scanner};
use super::starts;
use super::tool::{self, first_lines, TempFolder};
use super::version::{self, Version};
use super::world::{Elsewhere, RequestField, World};
use super::{services as named, DiffArgs, FAILED_ON, NO_RESULT, VERSIONS, WRONG_ARGUMENTS};
use crate::output::Format;
use anyhow::{bail, ensure, Context, Result};
use serde::Serialize;
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::hash::Hash;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

/// The version "the files as they are now", in this folder.
const FILES_NOW: &str = "files";
/// How long the result of a version stays after the last comparison with it.
const KEPT: Duration = Duration::from_secs(30 * 24 * 60 * 60);

pub fn run(a: &DiffArgs) -> Result<i32> {
    let after = Path::new(&a.after);
    if Language::of(&a.before).is_some() && !is_result(after) {
        return of_change(a);
    }
    if a.name.is_some() {
        bail!("--name works only with the folder of a service and a change, not with two results");
    }
    let mut out = Output::new(a);
    let known = match (is_result(&a.before), is_result(after)) {
        (true, true) => {
            let pair = Pair::of_results(&a.before, after, &SharedWorld::default())?;
            out.add(&pair)?
        }
        (false, false) => match (services_in(&a.before), services_in(after)) {
            (Some(old), Some(new)) => of_many(a, &old, &new, &mut out)?,
            (None, _) => bail!(
                "{} is no service and no result. Give the folder of a service (with go.mod, package.json or tsconfig.json) \
                 and a change, for example `panopticode diff . main`, or two folders with results",
                a.before.display()
            ),
            (_, None) => bail!(
                "{} has results, so the second argument must be a folder with results too: `{}` is none",
                a.before.display(),
                a.after
            ),
        },
        _ => bail!(
            "one of {} and {} is the result of one service, and the other one is not. Give two results of one service, \
             or two folders with the results of many services",
            a.before.display(),
            a.after
        ),
    };
    if !known {
        return Ok(WRONG_ARGUMENTS);
    }
    out.finish()
}

// ---- two results that exist

/// Is it the result of one service? A scan that failed leaves a note too.
fn is_result(folder: &Path) -> bool {
    [SCAN, service::FAILED, ROUTES]
        .iter()
        .any(|file| folder.join(file).is_file())
}

/// The services of a results folder, also those without a result. `None`: it is no results folder.
fn services_in(folder: &Path) -> Option<BTreeSet<String>> {
    let entries = std::fs::read_dir(folder).ok()?.flatten();
    let names = entries
        .filter(|entry| is_result(&entry.path()))
        .map(|entry| entry.file_name().to_string_lossy().into_owned());
    let names: BTreeSet<String> = names.filter(|name| !name.starts_with('.')).collect();
    (!names.is_empty()).then_some(names)
}

fn of_many(
    a: &DiffArgs,
    old: &BTreeSet<String>,
    new: &BTreeSet<String>,
    out: &mut Output,
) -> Result<bool> {
    let after = Path::new(&a.after);
    if old.is_disjoint(new) {
        bail!(
            "{} and {} have no service with the same name",
            a.before.display(),
            a.after
        );
    }
    let world = SharedWorld::default();
    for name in old.intersection(new) {
        let pair = Pair::of_results(&a.before.join(name), &after.join(name), &world)?;
        if !out.add(&pair)? {
            return Ok(false);
        }
    }
    for (folder, only) in [
        (&*a.before, old.difference(new)),
        (after, new.difference(old)),
    ] {
        out.only
            .push((folder.to_path_buf(), only.cloned().collect()));
    }
    Ok(true)
}

/// Two versions of one service. A version without a result has the reason.
struct Pair {
    service: String,
    before: Side,
    after: Side,
    /// Only for a change in a git repository
    change: Option<Change>,
    /// The other services of the results folder with this version of the service; it is made when a flow needs it
    world: SharedWorld,
    others: PathBuf,
    result: PathBuf,
}

/// All pairs of two results folders use the same services. `None`: there are no other services.
type SharedWorld = Rc<OnceCell<Option<World>>>;

struct Side {
    result: std::result::Result<Service, String>,
    /// Empty: not known, or the files as they are now
    commit: String,
    /// The scan read files with changes that are not in the commit
    changed: bool,
}

/// What the repository says about a change.
struct Change {
    changes: Changes,
    before: Code,
    after: Code,
    files_now: bool,
}

impl Pair {
    /// `world`: the services in the folder of `after`.
    fn of_results(before: &Path, after: &Path, world: &SharedWorld) -> Result<Pair> {
        let (old, new) = (Side::of_result(before)?, Side::of_result(after)?);
        let name = |side: &Side| side.result.as_ref().ok().map(|s| s.name.clone());
        let folder = after
            .canonicalize()
            .context("the result after the change")?;
        let of_folder = || {
            let name = folder.file_name().unwrap_or_default();
            name.to_string_lossy().into_owned()
        };
        if let (Some(old), Some(new)) = (name(&old), name(&new)) {
            ensure!(
                old == new,
                "{} is a result of `{old}`, and {} is a result of `{new}`: give two results of the same service",
                before.display(),
                after.display()
            );
        }
        Ok(Pair {
            service: name(&new).or_else(|| name(&old)).unwrap_or_else(of_folder),
            before: old,
            after: new,
            change: None,
            world: world.clone(),
            others: folder.parent().unwrap_or(&folder).to_path_buf(),
            result: folder,
        })
    }

    /// The name of the service in its results folder.
    fn name_in_folder(&self) -> String {
        let name = self.result.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }

    fn world(&self) -> Result<Option<&World>> {
        if self.world.get().is_none() {
            let name = self.name_in_folder();
            let has_others =
                self.others.is_dir() && services(&self.others)?.iter().any(|other| *other != name);
            let world = has_others
                .then(|| World::with_version(&self.others, &name, &self.result))
                .transpose()?;
            let _ = self.world.set(world);
        }
        Ok(self.world.get().and_then(Option::as_ref))
    }
}

impl Side {
    fn of_result(folder: &Path) -> Result<Side> {
        if !folder.join(ROUTES).is_file() {
            return Ok(Side {
                result: Err(format!(
                    "the scan did not finish, see {}",
                    folder.join("log").display()
                )),
                commit: String::new(),
                changed: false,
            });
        }
        let service = load(folder)?;
        Ok(Side {
            commit: service.scan.commit.clone(),
            changed: service.scan.changed,
            result: Ok(service),
        })
    }
}

/// Reads the result of one service. Its folder can have another name than the service.
fn load(folder: &Path) -> Result<Service> {
    let real = folder
        .canonicalize()
        .with_context(|| format!("cannot open {}", folder.display()))?;
    let (Some(parent), Some(name)) = (real.parent(), real.file_name()) else {
        bail!("{} is no result of a service", folder.display());
    };
    let mut service = Service::load(parent, &name.to_string_lossy())?;
    if !service.scan.service.is_empty() {
        service.name.clone_from(&service.scan.service);
    }
    Ok(service)
}

// ---- a change in a git repository

/// Scans both versions of a change and compares them.
fn of_change(a: &DiffArgs) -> Result<i32> {
    let service = named::name_all(
        std::slice::from_ref(&a.before),
        a.name.as_deref(),
        a.how.language,
    )?;
    let service = &service[0];
    let temp = TempFolder::new()?;
    let here = version::read(&service.folder, &a.at.results, service.language, &temp)?;
    ensure!(
        !here.root.as_os_str().is_empty(),
        "{} is in no git repository, so there is no change to look at. Scan both versions and compare the results: \
         `panopticode diff <result before> <result after>`",
        a.before.display()
    );
    let repository = Repository::open(&here.root, &service.name)?;
    let Commits {
        before: base,
        after: head,
        is_contained,
    } = commits(&repository, &a.after)?;
    let results = std::path::absolute(&a.at.results).context("--results")?;
    service::make_writable(&results)?;
    tool::make_folder(&results.join(VERSIONS))?;
    let scanner = |version: &str| {
        let own = results.join(VERSIONS).join(version);
        Scanner::new(&own, &a.how, [service.language], 1)?.joined_with(&results)
    };
    let old = scanner(&base)?;
    if let Some(classes) = &a.print.fail_on {
        // a typo must show before the scan
        if let Err(message) = FailOn::parse(classes, &old.classes()) {
            eprintln!("error: {message}");
            return Ok(WRONG_ARGUMENTS);
        }
    }
    let mut out = Output::new(a);
    if head.as_ref() == Some(&base) {
        out.nothing_to_compare(&service.name, &base, is_contained)?;
        return out.finish();
    }
    let new = scanner(head.as_deref().unwrap_or(FILES_NOW))?;
    let scan_commit = |scanner: &Scanner, commit: &str| -> Result<Outcome> {
        let code = TempFolder::new()?;
        write_files(&repository, commit, code.path())?;
        if !service.language.is_in(&code.path().join(&here.subfolder)) {
            return Ok(Outcome {
                service: service.name.clone(),
                end: End::Failed(no_service(commit, &here.subfolder, service.language)),
            });
        }
        let language = service.language;
        language.complete(&here.root, code.path(), &here.subfolder)?;
        let mut outcome = scanner.one_commit(code.path(), commit, &here, service)?;
        match &mut outcome.end {
            End::Failed(reason) => explain(reason, code.path(), &here, language),
            End::Unchanged(_) => eprintln!("{}: the older result is used again", short(commit)),
            End::Done(_) => {}
        }
        Ok(outcome)
    };
    let before = || {
        eprintln!("scan before the change: {}", short(&base));
        scan_commit(&old, &base)
    };
    let after = || match &head {
        Some(head) => {
            eprintln!("scan after the change: {}", short(head));
            scan_commit(&new, head)
        }
        None => {
            eprintln!("scan after the change: the files as they are now");
            new.one(service)
        }
    };
    let (before, after) = if new.has_memory_for(2) {
        std::thread::scope(|threads| {
            let before = threads.spawn(before);
            let after = after();
            let before = before.join();
            let before = before.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            Ok::<_, anyhow::Error>((before?, after?))
        })?
    } else {
        (before()?, after()?)
    };

    let result = |version: &str| results.join(VERSIONS).join(version).join(&service.name);
    let side = |outcome: Outcome, folder: PathBuf, commit: &str| -> Result<Side> {
        let result = match outcome.end {
            End::Failed(reason) => Err(reason),
            End::Unchanged(_) | End::Done(_) => Ok(load(&folder)?),
        };
        Ok(Side {
            result,
            commit: commit.to_string(),
            changed: false,
        })
    };
    // both sides use the packages of the repository
    let warning = after
        .note()
        .and_then(|n| service::packages_warning(&service.name, n));
    if let Some(warning) = warning {
        eprintln!("{warning}");
    }
    if let Some(file) = other_packages(&repository, &service, &here.subfolder, &base, &head)? {
        eprintln!(
            "{}: the change has another `{file}`. Both versions were scanned with the packages that are installed now, \
             so a data flow through another version of a package is not in this answer",
            service.name
        );
    }
    let head_name = head.as_deref().unwrap_or(FILES_NOW);
    for version in [&base, head_name] {
        touch(&results.join(VERSIONS).join(version));
    }
    forget_old_versions(&results.join(VERSIONS));
    let before = side(before, result(&base), &base)?;
    let after = side(after, result(head_name), head.as_deref().unwrap_or(""))?;
    let folder = here.subfolder.as_str();
    let code = Code::of_version(repository, service.language, folder, head.clone());
    let changes = {
        // files of the repository outside of the service, that a flow goes through
        let services = [&before, &after].into_iter().flat_map(|s| &s.result);
        let files = services.flat_map(|s| s.hops.iter().map(|hop| hop.place.file.as_str()));
        let outside: BTreeSet<&str> = files.filter(|file| file.starts_with("../")).collect();
        changes(&code, &base, head.as_deref(), &outside)?
    };
    let repository = Repository::open(&here.root, &service.name)?;
    let pair = Pair {
        service: service.name.clone(),
        before,
        after,
        change: Some(Change {
            changes,
            before: Code::of_version(repository, service.language, folder, Some(base)),
            after: code,
            files_now: head.is_none(),
        }),
        world: SharedWorld::default(),
        result: result(head_name),
        others: results.clone(),
    };
    if !out.add(&pair)? {
        return Ok(WRONG_ARGUMENTS);
    }
    out.finish()
}

/// A file about the installed packages that is not the same in both versions, when both versions share these packages.
fn other_packages(
    repository: &Repository,
    service: &named::Code,
    subfolder: &str,
    base: &str,
    head: &Option<String>,
) -> Result<Option<String>> {
    let names = service.language.lock_files();
    if names.is_empty() {
        return Ok(None);
    }
    let mut arguments = vec!["diff", "--name-only", "-z", base];
    arguments.extend(head.as_deref());
    // the package manager reads the files in the folder of the service and above it
    let above = Path::new(subfolder).ancestors();
    let files: Vec<String> = above
        .flat_map(|folder| names.iter().map(move |name| folder.join(name)))
        .map(|file| format!(":(top,literal){}", file.display()))
        .collect();
    arguments.push("--");
    arguments.extend(files.iter().map(String::as_str));
    let changed = repository.git(&arguments)?;
    let first = changed.split('\0').find(|file| !file.is_empty());
    Ok(first.map(str::to_string))
}

/// The commits before and after a change: `<base>..<head>` or `<base>`. No second one: the files as they are now. The
/// first one is the last commit that both sides have, so the work of others on the base is no part of the change.
fn commits(repository: &Repository, change: &str) -> Result<Commits> {
    let (base, head) = match change.split_once("..") {
        Some((base, head)) => (base, Some(head.trim_start_matches('.'))),
        None => (change, None),
    };
    ensure!(
        !change.is_empty(),
        "the change is empty: write `<base>..<head>`, or `<base>` to compare with the files as they are now"
    );
    let is_shallow = || {
        let answer = repository.git(&["rev-parse", "--is-shallow-repository"]);
        answer.is_ok_and(|text| text.trim() == "true")
    };
    let commit = |name: &str| {
        let name = if name.is_empty() { "HEAD" } else { name };
        repository.commit(name).map_err(|e| {
            let clone = if is_shallow() {
                ("This is a shallow clone. ", " --unshallow")
            } else {
                ("", "")
            };
            let how = how_to_fetch(name, clone.1);
            e.context(format!("cannot compare `{change}`. {}{how}", clone.0))
        })
    };
    let (start, end) = (commit(base)?, commit(head.unwrap_or("HEAD"))?);
    let common = repository.git(&["merge-base", &start, &end]);
    let common = common.map_err(|_| {
        let how = if is_shallow() {
            "This is a shallow clone, and the common commit is missing. Get it with `git fetch --unshallow`"
        } else {
            "Give two commits of the same history"
        };
        anyhow::anyhow!("the two sides of `{change}` have no common commit. {how}")
    })?;
    // more than one common commit is possible after merges in both directions: each one is right
    let common = common.lines().next().unwrap_or(&start).to_string();
    Ok(Commits {
        is_contained: head.is_some() && end == common && end != start,
        before: common,
        after: head.map(|_| end),
    })
}

/// How to get a commit that the clone does not have. `git fetch origin main` alone makes no `origin/main` in a clone of
/// another single branch.
fn how_to_fetch(name: &str, option: &str) -> String {
    let branch = name.strip_prefix("origin/").unwrap_or(name);
    let is_hash = name.len() >= 7 && name.bytes().all(|c| c.is_ascii_hexdigit());
    if name == "HEAD" || name.contains(['~', '^', '@']) {
        return format!("Get the missing commits with `git fetch{option}`");
    }
    if is_hash {
        return format!("Get it with `git fetch{option} origin {name}`");
    }
    let write = if branch == name {
        format!(", and write `origin/{branch}` for it")
    } else {
        String::new()
    };
    format!("Get it with `git fetch{option} origin {branch}:refs/remotes/origin/{branch}`{write}")
}

/// The two commits that a comparison reads.
struct Commits {
    before: String,
    /// `None`: the files as they are now
    after: Option<String>,
    /// The base already has all commits of the head
    is_contained: bool,
}

/// Writes all files of a commit into an empty folder. The repository, its index and its files stay as they are.
/// `git archive` would leave out the files that `.gitattributes` excludes from an archive.
fn write_files(repository: &Repository, commit: &str, folder: &Path) -> Result<()> {
    let temp = TempFolder::new()?;
    let index = temp.path().join("index");
    let git = |arguments: &[&str]| -> Result<()> {
        let mut command = version::git(&repository.folder);
        // these settings of the user would write into the repository, or leave files out
        for setting in [
            "core.splitIndex=false",
            "core.sparseCheckout=false",
            "index.sparse=false",
        ] {
            command.args(["-c", setting]);
        }
        command.args(arguments).env("GIT_INDEX_FILE", &index);
        // the code is in the repository itself. Large files are data, and git-lfs would load them from the network
        command.env("GIT_LFS_SKIP_SMUDGE", "1");
        let done = version::run_git(&mut command, &temp)?;
        ensure!(
            done.ok(),
            "cannot read the files of the commit {}. In a shallow or partial clone, get them with `git fetch \
             --unshallow`. git says:\n{}",
            short(commit),
            first_lines(&done.errors, 5)
        );
        Ok(())
    };
    let prefix = format!("--prefix={}/", folder.display());
    git(&["read-tree", commit])?;
    git(&["checkout-index", "--all", "--force", "--quiet", &prefix])
}

fn no_service(commit: &str, folder: &str, language: Language) -> String {
    let place = if folder.is_empty() {
        "root folder of the repository".to_string()
    } else {
        format!("folder `{}`", folder.trim_end_matches('/'))
    };
    format!(
        "the commit {} has no {} file in the {place}. A new service has nothing to compare with: \
         `panopticode scan` shows its routes",
        short(commit),
        language.marker_names()
    )
}

/// Adds the usual reason why code does not build outside of its repository.
fn explain(reason: &mut String, root: &Path, here: &Version, language: Language) {
    let uses_other_code = || language.uses_other_code(&root.join(&here.subfolder), root, "");
    let missing = if root.join(".gitmodules").is_file() {
        "The repository has submodules, and a commit has only their names.".to_string()
    } else if uses_other_code() {
        let files = language.names_other_code();
        format!("{files} names a folder that is not in the repository.")
    } else {
        return;
    };
    reason.push_str(&format!(
        "\n{missing} Scan both versions yourself, and compare the results: `panopticode diff <result before> <result \
         after>`"
    ));
}

/// Removes the results of the versions that nobody compared for some time. Each result is there only to make the next
/// comparison faster.
fn forget_old_versions(versions: &Path) {
    let is_version = |name: &str| {
        name == FILES_NOW || name.len() >= 40 && name.bytes().all(|b| b.is_ascii_hexdigit())
    };
    for entry in std::fs::read_dir(versions).into_iter().flatten().flatten() {
        // of the entry itself: a symbolic link is no folder
        let Ok(about) = entry.metadata() else {
            continue;
        };
        let age = about.modified().ok().and_then(|t| t.elapsed().ok());
        let is_old = age.is_some_and(|age| age > KEPT);
        if about.is_dir() && is_old && is_version(&entry.file_name().to_string_lossy()) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Notes that this version was compared now.
fn touch(version: &Path) {
    if let Ok(folder) = std::fs::File::open(version) {
        let _ = folder.set_modified(SystemTime::now());
    }
}

fn short(commit: &str) -> &str {
    first_letters(commit, 10)
}

// ---- the comparison

/// One field of a request that arrives at one place.
#[derive(Clone, Copy)]
struct Flow<'s> {
    service: &'s Service,
    route: &'s Route,
    field: &'s RouteField,
    start: StartName<'s>,
    /// Before the change these checks made the same flow harmless, and now nothing does
    checks_before: Option<&'s [String]>,
}

/// The place of a flow, without a line number.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Goal<'s> {
    kind: &'s str,
    file: &'s str,
    function: String,
    /// The rule of the sink, or the called method and its field
    call: &'s str,
}

/// The name of a start in the new version. `true`: only the old version has the start.
type StartName<'s> = (&'s str, bool);

/// Old name -> new name of the starts, see `starts::new_names`.
type NewNames<'s> = HashMap<&'s str, &'s str>;

/// Start, place and field.
type Key<'s> = (StartName<'s>, Goal<'s>, &'s str);

/// The start of a route. It stays the same when the code moves: a message or a header has the name of its type or
/// function, and not of the function that reads it. `new_names`: for the old version, see `starts`.
fn start_of<'s>(route: &'s Route, new_names: Option<&NewNames<'s>>) -> StartName<'s> {
    match (&route.start, new_names) {
        (Some((StartKind::Message | StartKind::Value, name)), _) => (name, false),
        (_, Some(new_names)) if names::in_file(&route.method).is_some() => {
            match new_names.get(route.method.as_str()) {
                Some(name) => (name, false),
                None => (&route.method, true),
            }
        }
        _ => (&route.method, false),
    }
}

impl<'s> Flow<'s> {
    fn end(&self) -> Goal<'s> {
        let best = &self.service.findings[self.route.finding];
        Goal {
            kind: &self.route.kind,
            // the folder of the module cache is not the same on each machine
            file: print::library_path(&best.sink.file).unwrap_or(&best.sink.file),
            function: names::without_numbers(&plain_name(&best.sink_function)).to_string(),
            call: &self.route.call,
        }
    }

    fn key(&self) -> Key<'s> {
        (self.start, self.end(), &self.field.name)
    }

    fn is_call(&self) -> bool {
        self.route.called.is_some()
    }

    /// No check and no conversion on the way makes the data harmless for this place.
    fn is_open(&self) -> bool {
        self.service.findings[self.field.finding].plain
    }

    /// This flow, which had the checks of `before`.
    fn without_checks_of(self, before: &Flow<'s>) -> Flow<'s> {
        let finding = &before.service.findings[before.field.finding];
        Flow {
            checks_before: Some(&finding.value_types),
            ..self
        }
    }

    /// The called method and field, or nothing.
    fn called(&self) -> &'s str {
        if self.is_call() {
            &self.route.call
        } else {
            ""
        }
    }

    fn rule(&self) -> &'s str {
        if self.is_call() {
            &self.route.call
        } else {
            &self.service.findings[self.field.finding].sink_rule
        }
    }

    /// What a reviewer asks: does the field go to a log, to this field of another service, or to exactly this place?
    fn goal(&self) -> (&'s str, &'s str, Option<Goal<'s>>) {
        let kind = self.route.kind.as_str();
        match kind {
            "log" => (kind, "", None),
            _ if self.is_call() => (kind, self.called(), None),
            _ => (kind, "", Some(self.end())),
        }
    }
}

/// Lists by key, in the order in which the keys came.
struct Groups<K, T> {
    places: HashMap<K, usize>,
    lists: Vec<Vec<T>>,
}

impl<K: Hash + Eq, T> Groups<K, T> {
    fn new(items: impl IntoIterator<Item = (K, T)>) -> Groups<K, T> {
        let mut groups = Groups {
            places: HashMap::new(),
            lists: Vec::new(),
        };
        for (key, item) in items {
            let place = *groups.places.entry(key).or_insert(groups.lists.len());
            if place == groups.lists.len() {
                groups.lists.push(Vec::new());
            }
            groups.lists[place].push(item);
        }
        groups
    }

    fn get(&self, key: &K) -> &[T] {
        self.places
            .get(key)
            .map_or(&[], |&place| &self.lists[place])
    }

    fn get_mut(&mut self, key: &K) -> Option<&mut Vec<T>> {
        self.places.get(key).map(|&place| &mut self.lists[place])
    }
}

type Flows<'s> = Groups<Key<'s>, Flow<'s>>;

fn flows<'s>(service: &'s Service, guesses: bool, new_names: Option<&NewNames<'s>>) -> Flows<'s> {
    let routes = service.routes.iter().chain(&service.others);
    let all = routes.flat_map(|route| {
        route.fields.iter().map(move |field| Flow {
            service,
            route,
            field,
            start: start_of(route, new_names),
            checks_before: None,
        })
    });
    Groups::new(
        all.filter(|flow| guesses || flow.field.level.strong())
            .map(|flow| (flow.key(), flow)),
    )
}

/// How near a flow is to the changed code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
enum Near {
    ChangedLine,
    ChangedFunction,
    No,
}

/// The two versions, for the comparison.
struct Versions<'s> {
    old: &'s Service,
    new: &'s Service,
    changes: Option<&'s Changes>,
}

impl<'s> Versions<'s> {
    fn near(&self, flow: &Flow) -> Near {
        let Some(changes) = self.changes else {
            return Near::No;
        };
        let finding = flow.field.finding;
        // the changed lines have the numbers of the new version
        let is_new = std::ptr::eq(flow.service, self.new);
        let on_changed_line = || {
            let lines = flow.service.lines(finding);
            lines.iter().any(|line| changes.has_line(line))
        };
        if is_new && on_changed_line() {
            return Near::ChangedLine;
        }
        if changes.touches(flow.service, finding, is_new) {
            return Near::ChangedFunction;
        }
        Near::No
    }

    /// The flows of `x` that `y` does not have. One function can have more places of the same kind: then the numbers
    /// decide, first for the flows without a check. The places next to the changed code count as the new ones.
    fn only(&self, x: &Flows<'s>, y: &Flows<'s>) -> Vec<Flow<'s>> {
        let mut only = Vec::new();
        for flows in &x.lists {
            let others = y.get(&flows[0].key());
            let more = flows.len().saturating_sub(others.len());
            if more > 0 {
                let (open, checked) = self.by_check(flows);
                let more_open = open.len().saturating_sub(self.by_check(others).0.len());
                let more_open = more_open.min(more);
                only.extend(open.into_iter().take(more_open));
                only.extend(checked.into_iter().take(more - more_open));
            }
        }
        only
    }

    /// The flows of one key that had a check before the change and have none now. `only` has those that `before` does
    /// not have at all.
    fn without_check(&self, flows: &[Flow<'s>], before: &[Flow<'s>]) -> Vec<Flow<'s>> {
        let more = flows.len().saturating_sub(before.len());
        let ((open, _), (open_before, checked_before)) =
            (self.by_check(flows), self.by_check(before));
        let more_open = open.len().saturating_sub(open_before.len());
        let open = open.into_iter().take(more_open).skip(more);
        open.zip(&checked_before)
            .map(|(flow, before)| flow.without_checks_of(before))
            .collect()
    }

    /// The flows without a check, and those with one. Each list begins next to the changed code.
    fn by_check(&self, flows: &[Flow<'s>]) -> (Vec<Flow<'s>>, Vec<Flow<'s>>) {
        let mut flows = flows.to_vec();
        flows.sort_by_cached_key(|flow| (self.near(flow), flow.route.place.to_string()));
        flows.into_iter().partition(Flow::is_open)
    }

    fn compare(&self, guesses: bool) -> Difference<'s> {
        let nothing = BTreeMap::new();
        let renamed = self.changes.map_or(&nothing, |changes| &changes.renamed);
        let new_names = starts::new_names(self.old, self.new, renamed);
        let old = |guesses| flows(self.old, guesses, Some(&new_names));
        let new = |guesses| flows(self.new, guesses, None);
        let (shown_old, shown_new) = (old(guesses), new(guesses));
        let (all_old, all_new) = (old(true), new(true));
        // A flow is not new when the code before the change had it as a guess, and not gone when it is a guess now:
        // there the engine knows more or less, and the program does the same.
        let hidden = |flows: Vec<Flow<'s>>| -> Vec<Flow<'s>> {
            let is_hidden = |flow: &Flow| !guesses && !flow.field.level.strong();
            flows.into_iter().filter(is_hidden).collect()
        };
        let (new, gone, mut moved) = pair_up(
            self.only(&shown_new, &all_old),
            self.only(&shown_old, &all_new),
        );
        let (new, guess_gone, from_guess) = pair_up(new, hidden(self.only(&all_old, &all_new)));
        moved.extend(from_guess);
        let (guess_new, gone, to_guess) = pair_up(hidden(self.only(&all_new, &all_old)), gone);
        let (guess_new, _, _) = pair_up(guess_new, guess_gone);
        let (guess_new, _) = split(guess_new, &all_old);
        let (mut new, more) = split(new, &all_old);
        let (gone, fewer) = split(gone, &all_new);
        // The data arrived before the change too, but a check made it harmless. For a reviewer such a flow is new.
        let lost_check = |(new, old): &Moved<'s>| new.is_open() && !old.is_open();
        let (without_check, mut moved): (Vec<_>, Vec<_>) = moved.into_iter().partition(lost_check);
        moved.extend(to_guess);
        new.extend(
            without_check
                .iter()
                .map(|(new, old)| new.without_checks_of(old)),
        );
        let mut same = 0;
        for flows in &shown_new.lists {
            let key = flows[0].key();
            let without_check = self.without_check(flows, all_old.get(&key));
            same += (flows.len() - without_check.len()).min(shown_old.get(&key).len());
            new.extend(without_check);
        }
        Difference {
            new,
            gone,
            moved,
            more,
            fewer,
            same,
            new_with_a_guess: guess_new.len(),
        }
    }
}

/// A flow after the change, and the same flow before it.
type Moved<'s> = (Flow<'s>, Flow<'s>);

struct Difference<'s> {
    new: Vec<Flow<'s>>,
    gone: Vec<Flow<'s>>,
    moved: Vec<Moved<'s>>,
    /// The flow existed, and now arrives at more places
    more: Vec<Flow<'s>>,
    fewer: Vec<Flow<'s>>,
    /// Number of flows that did not change
    same: usize,
    /// Number of new flows that are not shown, because they have a guess
    new_with_a_guess: usize,
}

/// Takes out the flows that are gone at one place and new at another place of the same kind, for the same method and
/// field: the code moved, or another function logs or sends the value now. First the pairs with the same rule, and
/// there first those that both have a check or both have none.
fn pair_up<'s>(
    mut new: Vec<Flow<'s>>,
    mut gone: Vec<Flow<'s>>,
) -> (Vec<Flow<'s>>, Vec<Flow<'s>>, Vec<Moved<'s>>) {
    let mut moved = Vec::new();
    let ends: [fn(&Flow<'s>) -> &'s str; 2] = [Flow::rule, Flow::called];
    for (end, by_check) in ends.into_iter().flat_map(|end| [(end, true), (end, false)]) {
        let same = |flow: &Flow<'s>| {
            (
                flow.start,
                flow.field.name.as_str(),
                flow.route.kind.as_str(),
                end(flow),
                by_check && flow.is_open(),
            )
        };
        let mut old = Groups::new(gone.into_iter().map(|flow| (same(&flow), flow)));
        let mut rest = Vec::new();
        for flow in new {
            match old.get_mut(&same(&flow)).filter(|flows| !flows.is_empty()) {
                Some(flows) => moved.push((flow, flows.remove(0))),
                None => rest.push(flow),
            }
        }
        new = rest;
        gone = old.lists.into_iter().flatten().collect();
    }
    (new, gone, moved)
}

/// The flows whose goal the other version does not have, and the rest. A flow without a check needs one without a check.
fn split<'s>(flows: Vec<Flow<'s>>, other: &Flows<'s>) -> (Vec<Flow<'s>>, Vec<Flow<'s>>) {
    let goal = |flow: &Flow<'s>| (flow.start, flow.field.name.as_str(), flow.goal());
    let others = || other.lists.iter().flatten();
    let known: HashSet<_> = others().map(goal).collect();
    let open: HashSet<_> = others().filter(|flow| flow.is_open()).map(goal).collect();
    flows.into_iter().partition(|flow| {
        let known = if flow.is_open() { &open } else { &known };
        !known.contains(&goal(flow))
    })
}

// ---- the report

/// The flows of one method to one place, with a route that has only these fields.
struct Arrival<'s> {
    service: &'s Service,
    route: Route,
    id: String,
    near: Near,
    /// See `Flow::checks_before`
    checks_before: Option<&'s [String]>,
}

impl<'s> Arrival<'s> {
    /// One entry for each method and place. The fields that lost a check have an own one.
    fn all(flows: &[Flow<'s>], versions: &Versions<'s>, ids: &Ids<'s>) -> Vec<Arrival<'s>> {
        let places = Groups::new(flows.iter().map(|flow| {
            let (start, end, _) = flow.key();
            ((start, end, &flow.route.place, flow.checks_before), *flow)
        }));
        let arrival = |flows: &Vec<Flow<'s>>| {
            let fields: BTreeMap<&str, &Flow> = flows
                .iter()
                .map(|flow| (flow.field.name.as_str(), flow))
                .collect();
            let first = *fields.values().next()?;
            Some(Arrival {
                service: first.service,
                id: ids.of(first.route),
                near: versions.near(first),
                checks_before: first.checks_before,
                route: Route {
                    fields: fields.values().map(|flow| flow.field.clone()).collect(),
                    finding: first.field.finding,
                    level: first.field.level,
                    ..first.route.clone()
                },
            })
        };
        let mut arrivals: Vec<Arrival> = places.lists.iter().filter_map(arrival).collect();
        arrivals.sort_by_cached_key(|a| {
            (
                a.near,
                a.route.kind != "log",
                a.route.method.clone(),
                a.route.place.to_string(),
            )
        });
        arrivals
    }

    fn found(&self) -> Found<'_> {
        Found {
            route: &self.route,
            id: self.id.clone(),
        }
    }

    fn json(&self) -> RouteJson<'_> {
        print::route_json(self.service, &self.found(), true)
    }

    fn names(&self) -> Vec<&str> {
        self.route.fields.iter().map(|f| f.name.as_str()).collect()
    }

    /// The start in words: `field` of `method`.
    fn origin(&self) -> String {
        origin(&self.route, &self.names())
    }

    fn steps(&self) -> Vec<Step> {
        let mut steps = self.service.steps(self.route.finding);
        steps.retain(|step| step.line != 0);
        steps
    }
}

fn origin(route: &Route, fields: &[&str]) -> String {
    const MOST: usize = 6;
    fields_of(fields, &start_words(route), MOST)
}

/// The end of a route in words.
fn end_in_words(route: &Route) -> String {
    let place = place_in_words(&route.place);
    match &route.called {
        None => format!("{} {place}", word(&route.kind)),
        Some((method, field)) if field.is_empty() => {
            format!("the request `{}` at {place}", without_key(method))
        }
        Some((method, field)) => {
            format!(
                "field `{field}` of the request `{}` at {place}",
                without_key(method)
            )
        }
    }
}

fn place_in_words(place: &Place) -> String {
    format!("`{}:{}`", short_path(&place.file), place.line)
}

/// The ids of all routes of a service, the same as `scan` gives them.
struct Ids<'s>(
    HashMap<*const Route, String>,
    std::marker::PhantomData<&'s ()>,
);

impl<'s> Ids<'s> {
    fn new(service: &'s Service) -> Ids<'s> {
        let found = print::found_routes(service).into_iter();
        Ids(
            found.map(|f| (std::ptr::from_ref(f.route), f.id)).collect(),
            std::marker::PhantomData,
        )
    }

    fn of(&self, route: &'s Route) -> String {
        let id = self.0.get(&std::ptr::from_ref(route));
        id.cloned().unwrap_or_default()
    }
}

/// The report about one service, as JSON has it. The text has the same data.
#[derive(Serialize)]
struct Report<'s> {
    name: &'s str,
    project: &'s str,
    /// The folder of the service in its repository
    folder: &'s str,
    before: VersionJson<'s>,
    after: VersionJson<'s>,
    /// Not there when the code of the change is not known
    #[serde(skip_serializing_if = "Option::is_none")]
    changed: Option<ChangedJson<'s>>,
    counts: Counts,
    new: Vec<ArrivalJson<'s>>,
    gone: Vec<ArrivalJson<'s>>,
    moved: Vec<MovedJson<'s>>,
    /// More places for a flow that existed
    more: Vec<ArrivalJson<'s>>,
    /// Fewer places for a flow that still exists
    fewer: Vec<ArrivalJson<'s>>,
    /// What is not in this answer
    notes: Vec<String>,
    /// What limited the scans; also a part of `notes`
    #[serde(skip)]
    limits: Vec<String>,
}

/// A service without a comparison.
#[derive(Serialize)]
struct Unknown<'s> {
    name: &'s str,
    /// The sides without a result, and why
    no_result: Vec<NoResult<'s>>,
}

#[derive(Serialize)]
struct NoResult<'s> {
    /// `before` or `after`
    side: &'static str,
    commit: &'s str,
    reason: &'s str,
}

#[derive(Serialize)]
struct VersionJson<'s> {
    /// Empty: not known, or the files as they are now
    commit: &'s str,
    /// The scan read files with changes that are not in the commit
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    changed: bool,
    /// The level of the scan
    level: &'s str,
}

#[derive(Serialize)]
struct ChangedJson<'s> {
    #[serde(skip)]
    language: Language,
    /// Number of changed files with source code
    files: usize,
    functions: Vec<FunctionJson<'s>>,
}

#[derive(Serialize)]
struct FunctionJson<'s> {
    file: &'s str,
    function: &'s str,
}

/// Numbers of flows: a flow is one field at one place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
struct Counts {
    new: usize,
    gone: usize,
    moved: usize,
    more: usize,
    fewer: usize,
    same: usize,
    /// These are not shown. 0 with `--guesses`: there they are in `new`
    new_with_a_guess: usize,
}

/// The flows of one method to one place.
#[derive(Serialize)]
struct ArrivalJson<'s> {
    #[serde(flatten)]
    route: RouteJson<'s>,
    /// `changed_line`, `changed_function` or `no`. Only for a change in a git repository
    #[serde(skip_serializing_if = "Option::is_none")]
    touches: Option<Near>,
    /// The checks that made this flow harmless before the change. Only when nothing makes it harmless now
    #[serde(skip_serializing_if = "Option::is_none")]
    checks_before: Option<&'s [String]>,
    /// The changed lines on the way
    #[serde(skip_serializing_if = "Vec::is_empty")]
    changed_lines: Vec<LineJson>,
    /// Only for new flows, when the results folder has other services
    #[serde(flatten)]
    elsewhere: Option<Elsewhere>,
    #[serde(skip)]
    arrival: &'s Arrival<'s>,
}

#[derive(Serialize)]
struct LineJson {
    #[serde(flatten)]
    place: Place,
    code: String,
}

#[derive(Serialize)]
struct MovedJson<'s> {
    from: Place,
    to: Place,
    fields: Vec<&'s str>,
    method: &'s str,
    kind: &'s str,
    #[serde(skip)]
    route: &'s Route,
}

/// The parts of a comparison that a report borrows.
struct Compared<'s> {
    versions: Versions<'s>,
    difference: Difference<'s>,
    new: Vec<Arrival<'s>>,
    gone: Vec<Arrival<'s>>,
    more: Vec<Arrival<'s>>,
    fewer: Vec<Arrival<'s>>,
}

impl<'s> Compared<'s> {
    fn new(old: &'s Service, new: &'s Service, pair: &'s Pair, guesses: bool) -> Compared<'s> {
        let versions = Versions {
            old,
            new,
            changes: pair.change.as_ref().map(|change| &change.changes),
        };
        let difference = versions.compare(guesses);
        let (old_ids, new_ids) = (Ids::new(old), Ids::new(new));
        let after = |flows: &[Flow<'s>]| Arrival::all(flows, &versions, &new_ids);
        let before = |flows: &[Flow<'s>]| Arrival::all(flows, &versions, &old_ids);
        let (new, more) = (after(&difference.new), after(&difference.more));
        let (gone, fewer) = (before(&difference.gone), before(&difference.fewer));
        Compared {
            new,
            gone,
            more,
            fewer,
            versions,
            difference,
        }
    }

    fn counts(&self) -> Counts {
        let d = &self.difference;
        Counts {
            new: d.new.len(),
            gone: d.gone.len(),
            moved: d.moved.len(),
            more: d.more.len(),
            fewer: d.fewer.len(),
            same: d.same,
            new_with_a_guess: d.new_with_a_guess,
        }
    }

    fn report(&'s self, pair: &'s Pair, guesses: bool) -> Result<Report<'s>> {
        let (old, new) = (self.versions.old, self.versions.new);
        let world = if self.new.is_empty() {
            None
        } else {
            pair.world()?
        };
        let view = |arrival: &'s Arrival<'s>, is_new: bool| {
            let elsewhere = world.filter(|_| is_new).map(|world| {
                let class = &new.findings[arrival.route.finding].sink_class;
                let fields = arrival.names();
                world.elsewhere(
                    &pair.name_in_folder(),
                    &arrival.route,
                    &fields,
                    class,
                    guesses,
                )
            });
            ArrivalJson {
                route: arrival.json(),
                touches: pair.change.as_ref().map(|_| arrival.near),
                checks_before: arrival.checks_before,
                changed_lines: pair
                    .change
                    .as_ref()
                    .filter(|_| is_new)
                    .map_or_else(Vec::new, |change| change.lines_of(arrival)),
                elsewhere,
                arrival,
            }
        };
        let views = |arrivals: &'s [Arrival<'s>], is_new: bool| -> Vec<ArrivalJson<'s>> {
            arrivals.iter().map(|a| view(a, is_new)).collect()
        };
        let changed = pair.change.as_ref().map(|change| ChangedJson {
            language: change.after.language,
            files: change.changes.files,
            functions: change
                .changes
                .functions
                .keys()
                .map(|(file, function)| FunctionJson { file, function })
                .collect(),
        });
        let limits = limits_of(old, new);
        Ok(Report {
            name: &pair.service,
            project: &new.scan.project,
            folder: &new.scan.folder,
            before: VersionJson {
                commit: &pair.before.commit,
                changed: pair.before.changed,
                level: &old.scan.level,
            },
            after: VersionJson {
                commit: &pair.after.commit,
                changed: pair.after.changed,
                level: &new.scan.level,
            },
            changed,
            counts: self.counts(),
            new: views(&self.new, true),
            gone: views(&self.gone, false),
            moved: moved_together(&self.difference.moved),
            more: views(&self.more, false),
            fewer: views(&self.fewer, false),
            notes: notes(new, &limits, guesses, self.difference.new_with_a_guess),
            limits,
        })
    }
}

impl Change {
    /// The changed lines that a flow of the new version goes through.
    fn lines_of(&self, arrival: &Arrival) -> Vec<LineJson> {
        let places = arrival.steps().into_iter().map(|step| Place {
            file: step.file,
            line: step.line,
        });
        places
            .filter(|place| self.changes.has_line(place))
            .map(|place| LineJson {
                code: self.after.statement(&place.file, place.line),
                place,
            })
            .collect()
    }
}

/// The fields that moved together: from one place to another one, for one method.
fn moved_together<'s>(moved: &[Moved<'s>]) -> Vec<MovedJson<'s>> {
    let groups = Groups::new(moved.iter().map(|(new, old)| {
        let places = (&old.route.place, &new.route.place);
        ((&new.route.method, places), (*new, *old))
    }));
    let together = |flows: Vec<Moved<'s>>| {
        let (new, old) = flows.first().copied()?;
        let fields: BTreeSet<&str> = flows.iter().map(|(n, _)| n.field.name.as_str()).collect();
        Some(MovedJson {
            from: old.route.place.clone(),
            to: new.route.place.clone(),
            fields: fields.into_iter().collect(),
            method: &new.route.method,
            kind: &new.route.kind,
            route: new.route,
        })
    };
    groups.lists.into_iter().filter_map(together).collect()
}

/// What limited the two scans.
fn limits_of(old: &Service, new: &Service) -> Vec<String> {
    let mut all = Vec::new();
    if old.scan.level != new.scan.level {
        all.push(format!(
            "The two scans ended on different levels (before: {}; after: {}). So a difference can come from the limits.",
            old.scan.level, new.scan.level
        ));
    }
    let after = service::missing(&new.name, &new.scan);
    let before = service::missing(&old.name, &old.scan).into_iter();
    let before: Vec<String> = before
        .filter(|note| !after.contains(note))
        .map(|note| format!("Before the change: {note}"))
        .collect();
    all.extend(after);
    all.extend(before);
    all
}

fn notes(new: &Service, limits: &[String], guesses: bool, hidden: usize) -> Vec<String> {
    let mut notes = limits.to_vec();
    notes.extend(always(new));
    let hidden = match hidden {
        _ if guesses => String::new(),
        0 => " Flows with a guess are not shown, use --guesses.".to_string(),
        n => format!(" {}", hidden_in_words(n)),
    };
    notes.push(format!(
        "A flow that is missing here can still exist.{hidden}"
    ));
    notes.push(
        "A new check does not make a flow gone. The engine does not compare other conditions on the way."
            .to_string(),
    );
    notes
}

fn hidden_in_words(new_with_a_guess: usize) -> String {
    let one = "new flow with a guess is not shown, use --guesses.";
    let many = "new flows with a guess are not shown, use --guesses.";
    count(new_with_a_guess, one, many)
}

// ---- the output

/// Collects the reports of all services and prints them.
struct Output<'a> {
    a: &'a DiffArgs,
    /// The parts of the text or of the JSON list
    parts: Vec<String>,
    runs: Vec<print::SarifRun<Vec<serde_json::Value>>>,
    /// New flows that `--fail-on` matches
    failed: usize,
    no_result: bool,
    /// The services that only the folder before the change has, and those that only the folder after it has
    only: Vec<(PathBuf, Vec<String>)>,
}

impl<'a> Output<'a> {
    fn new(a: &'a DiffArgs) -> Output<'a> {
        Output {
            a,
            parts: Vec::new(),
            runs: Vec::new(),
            failed: 0,
            no_result: false,
            only: Vec::new(),
        }
    }

    /// Compares one pair. `false`: `--fail-on` names a class that does not exist.
    fn add(&mut self, pair: &Pair) -> Result<bool> {
        let guesses = self.a.print.guesses;
        let (old, new) = match (&pair.before.result, &pair.after.result) {
            (Ok(old), Ok(new)) => (old, new),
            _ => {
                self.no_result = true;
                self.add_unknown(pair)?;
                return Ok(true);
            }
        };
        let compared = Compared::new(old, new, pair, guesses);
        if let Some(classes) = &self.a.print.fail_on {
            let mut known = print::known_classes(std::slice::from_ref(new));
            known.extend(print::known_classes(std::slice::from_ref(old)));
            let fail_on = match FailOn::parse(classes, &known) {
                Ok(fail_on) => fail_on,
                Err(message) => {
                    eprintln!("error: {message}");
                    return Ok(false);
                }
            };
            let matching = compared.new.iter();
            self.failed += matching.filter(|n| fail_on.matches(new, &n.route)).count();
        }
        if self.a.print.format == Format::Sarif {
            let new_routes = || compared.new.iter().filter(|n| n.route.called.is_none());
            let classes = new_routes().map(|n| print::class_of(new, &n.route));
            let classes: BTreeSet<&str> = classes.collect();
            let result = |n: &Arrival| {
                let mut result = print::sarif_result(new, &n.found(), true);
                result["baselineState"] = "new".into();
                if let Some(checks) = n.checks_before {
                    result["properties"]["checks_before"] = serde_json::json!(checks);
                }
                result
            };
            let results = new_routes().map(result).collect();
            self.runs
                .push(print::sarif_run(&pair.service, &classes, results));
            return Ok(true);
        }
        let report = compared.report(pair, guesses)?;
        self.parts.push(match self.a.print.format {
            Format::Json => serde_json::to_string_pretty(&report)?,
            _ => report.text(pair, self.a),
        });
        Ok(true)
    }

    fn add_unknown(&mut self, pair: &Pair) -> Result<()> {
        let sides = [("before", &pair.before), ("after", &pair.after)];
        let no_result = sides.into_iter().filter_map(|(side, version)| {
            Some(NoResult {
                side,
                commit: &version.commit,
                reason: version.result.as_ref().err()?,
            })
        });
        let unknown = Unknown {
            name: &pair.service,
            no_result: no_result.collect(),
        };
        let sides: Vec<&str> = unknown.no_result.iter().map(|n| n.side).collect();
        let mut text = format!(
            "{}: no result for the code {} the change. Nothing is known about the flows.\n",
            pair.service,
            sides.join(" and ")
        );
        for n in &unknown.no_result {
            eprintln!("{}, {} the change: {}", pair.service, n.side, n.reason);
        }
        match self.a.print.format {
            Format::Text => self.parts.push(text),
            Format::Json => self.parts.push(serde_json::to_string_pretty(&unknown)?),
            // a run without results would say that there are no new flows
            Format::Sarif => {
                text.truncate(text.trim_end().len());
                eprintln!("{text}");
            }
        }
        Ok(())
    }

    /// The two sides are the same commit.
    /// `is_contained`: the base has the head and more. This is right for a branch without a commit of its own, and it is
    /// a mistake when somebody exchanges the two sides.
    fn nothing_to_compare(
        &mut self,
        service: &str,
        commit: &str,
        is_contained: bool,
    ) -> Result<()> {
        #[derive(Serialize)]
        struct Same<'a> {
            name: &'a str,
            before: VersionJson<'a>,
            after: VersionJson<'a>,
            counts: Counts,
            notes: [&'a str; 1],
        }
        let version = || VersionJson {
            commit,
            changed: false,
            level: "",
        };
        let (words, note) = if is_contained {
            let commit = short(commit);
            (
                format!(
                    "nothing to compare. The base of the change already has the commit `{commit}`, so the change is \
                     empty. For the other direction, exchange the two sides of `{}`.",
                    self.a.after
                ),
                "The base already has the head, so the change is empty and nothing was scanned.",
            )
        } else {
            (
                format!(
                    "no data flow changed. Both sides of the change are the commit `{}`.",
                    short(commit)
                ),
                "Both sides of the change are the same commit, so nothing was scanned.",
            )
        };
        match self.a.print.format {
            Format::Text => self.parts.push(format!("{service}: {words}\n")),
            Format::Json => self.parts.push(serde_json::to_string_pretty(&Same {
                name: service,
                before: version(),
                after: version(),
                counts: Counts {
                    new: 0,
                    gone: 0,
                    moved: 0,
                    more: 0,
                    fewer: 0,
                    same: 0,
                    new_with_a_guess: 0,
                },
                notes: [note],
            })?),
            Format::Sarif => {
                self.runs
                    .push(print::sarif_run(service, &BTreeSet::new(), Vec::new()));
            }
        }
        Ok(())
    }

    /// Prints everything, and gives the exit code.
    fn finish(mut self) -> Result<i32> {
        for (folder, services) in &self.only {
            if services.is_empty() {
                continue;
            }
            let sentence = format!(
                "Only in {}, not compared: {}",
                folder.display(),
                join(services)
            );
            match self.a.print.format {
                Format::Text => self.parts.push(format!("{sentence}.\n")),
                _ => eprintln!("{sentence}"),
            }
        }
        let write = |text: String| Ok(std::io::stdout().write_all(text.as_bytes())?);
        let printed: Result<()> = match self.a.print.format {
            Format::Text => write(self.parts.join("\n")),
            Format::Json => write(json_document(&self.parts, &self.only)?),
            Format::Sarif => print::write_sarif(&self.runs, &mut std::io::stdout().lock()),
        };
        let printed = printed.and_then(|()| Ok(std::io::stdout().flush()?));
        if !print::is_cut(&printed) {
            printed.context("cannot write the report")?;
        }
        if self.failed > 0 {
            let new = count(self.failed, "new route matches", "new routes match");
            eprintln!("--fail-on: {new}");
        }
        // a service without a result weighs more than a flow that --fail-on names: something is not known
        Ok(match self {
            _ if self.no_result => NO_RESULT,
            _ if self.failed > 0 => FAILED_ON,
            _ => 0,
        })
    }
}

/// Puts the finished parts into one document. A line break inside of a text is written as `\n` in JSON, so each line
/// can move to the right.
fn json_document(parts: &[String], only: &[(PathBuf, Vec<String>)]) -> Result<String> {
    let mut out = String::from("{\n  \"version\": 1,\n");
    for (side, (_, services)) in ["only_before", "only_after"].iter().zip(only) {
        let _ = writeln!(out, "  \"{side}\": {},", serde_json::to_string(services)?);
    }
    out.push_str("  \"services\": [");
    for (number, part) in parts.iter().enumerate() {
        out.push_str(if number == 0 { "\n" } else { ",\n" });
        let lines: Vec<String> = part.lines().map(|line| format!("    {line}")).collect();
        out.push_str(&lines.join("\n"));
    }
    out.push_str("\n  ]\n}\n");
    Ok(out)
}

/// Source code for markdown. It can have backticks, and characters that a terminal acts on.
fn code_span(code: &str) -> String {
    let code: String = code
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if code.contains('`') {
        format!("`` {code} ``")
    } else {
        format!("`{code}`")
    }
}

/// The first items, and the number of the others.
fn first_of(items: impl ExactSizeIterator<Item = String>, most: usize) -> String {
    let more = items.len().saturating_sub(most);
    let shown = join(items.take(most));
    if more > 0 {
        format!("{shown} and {more} more")
    } else {
        shown
    }
}

impl Report<'_> {
    /// The report as markdown: it can be a comment in a merge request.
    fn text(&self, pair: &Pair, a: &DiffArgs) -> String {
        let c = self.counts;
        if c.new + c.gone + c.moved + c.more + c.fewer == 0 {
            let mut line = format!(
                "{}: no data flow changed ({}).",
                self.name,
                count(c.same, "flow is the same", "flows are the same")
            );
            if c.new_with_a_guess > 0 {
                let _ = write!(line, " {}", hidden_in_words(c.new_with_a_guess));
            }
            for limit in &self.limits {
                let _ = write!(line, " {limit}");
            }
            line.push('\n');
            return line;
        }
        let mut out = format!(
            "# {}: what the change does to the data flows\n\n{}\n\n",
            self.name,
            self.versions_in_words(pair)
        );
        let _ = writeln!(
            out,
            "**New flows: {}. Gone: {}. Moved: {}. Other places for the same flow: {} more, {} fewer. Not changed: {}.**\n",
            c.new, c.gone, c.moved, c.more, c.fewer, c.same
        );
        for (title, arrivals, is_new) in [("New", &self.new, true), ("Gone", &self.gone, false)] {
            if arrivals.is_empty() {
                continue;
            }
            let _ = writeln!(out, "## {title}\n");
            for (number, arrival) in arrivals.iter().take(a.max).enumerate() {
                let code = pair.change.as_ref();
                let code = code.map(|c| if is_new { &c.after } else { &c.before });
                arrival.write(&mut out, number + 1, code, a.steps);
            }
            write_more(&mut out, arrivals.len(), a.max);
            out.push('\n');
        }
        if !self.moved.is_empty() {
            out.push_str("## Moved\n\n");
            for moved in self.moved.iter().take(a.max) {
                let _ = writeln!(
                    out,
                    "- {}: {} → {}",
                    origin(moved.route, &moved.fields),
                    place_in_words(&moved.from),
                    end_in_words(moved.route)
                );
            }
            write_more(&mut out, self.moved.len(), a.max);
            out.push('\n');
        }
        if !(self.more.is_empty() && self.fewer.is_empty()) {
            out.push_str(
                "## Other places for the same flow\n\nThe field of this method went to a log (or to this field of the \
                 other service) before the change, and still does. Only the number of places is not the same.\n\n",
            );
            for (title, arrivals) in [("more", &self.more), ("fewer", &self.fewer)] {
                for arrival in arrivals.iter().take(a.max) {
                    let arrival = arrival.arrival;
                    let _ = writeln!(
                        out,
                        "- {title}: {} -> {}",
                        arrival.origin(),
                        end_in_words(&arrival.route)
                    );
                }
                write_more(&mut out, arrivals.len(), a.max);
            }
            out.push('\n');
        }
        super::ask::write_notes(&mut out, &self.notes);
        out
    }

    fn versions_in_words(&self, pair: &Pair) -> String {
        let version = |version: &VersionJson| match version.commit {
            "" => "a version without a commit".to_string(),
            commit if version.changed => {
                format!("`{}` and changes that are not in it", short(commit))
            }
            commit => format!("`{}`", short(commit)),
        };
        let after = match &pair.change {
            Some(change) if change.files_now => "the files as they are now".to_string(),
            _ => version(&self.after),
        };
        let mut words = format!("Before: {}. After: {after}.", version(&self.before));
        if let Some(changed) = &self.changed {
            let _ = write!(
                words,
                " Changed: {} in {}.",
                count(changed.functions.len(), "function", "functions"),
                count_files(changed.files, changed.language)
            );
        }
        words
    }
}

fn write_more(out: &mut String, all: usize, shown: usize) {
    if all > shown {
        let _ = writeln!(out, "\n… and {} more places, use --max", all - shown);
    }
}

impl ArrivalJson<'_> {
    fn write(&self, out: &mut String, number: usize, code: Option<&Code>, all_steps: bool) {
        let arrival = self.arrival;
        let route = &arrival.route;
        let near = match self.touches {
            None => "",
            Some(Near::ChangedLine) => " (a step is on a changed line)",
            Some(Near::ChangedFunction) => " (a step is in a changed function)",
            Some(Near::No) if self.checks_before.is_some() => {
                " (no step is in changed code: look for a changed check)"
            }
            Some(Near::No) => {
                " (no step is in changed code: look for a new library version or a changed type)"
            }
        };
        let _ = writeln!(
            out,
            "{number}. {} -> {}{near}",
            arrival.origin(),
            end_in_words(route)
        );
        let steps = arrival.steps();
        let _ = writeln!(out, "   - path{}: {}", self.path_of(), path(&steps));
        if print::is_checked(arrival.service, route, true) {
            out.push_str(
                "   - a check or a conversion on the way makes the data harmless for this place\n",
            );
        }
        if let Some(checks) = self.checks_before {
            out.push_str("   - no check any more: before the change, a check or a conversion on the way made the data harmless for this place");
            // `simple:int` is the type after a conversion, and no check
            let names = checks.iter().filter(|name| !name.contains(':'));
            let names: Vec<String> = names.map(|name| format!("`{name}`")).collect();
            if !names.is_empty() {
                let _ = write!(out, " ({})", names.join(", "));
            }
            out.push('\n');
        }
        if let Some(elsewhere) = &self.elsewhere {
            write_elsewhere(out, elsewhere);
        }
        if all_steps {
            for step in &steps {
                let text = code.map_or_else(String::new, |c| c.statement(&step.file, step.line));
                write_line(out, "step", &step.file, step.line, &text);
            }
        } else {
            for line in &self.changed_lines {
                write_line(
                    out,
                    "changed line",
                    &line.place.file,
                    line.place.line,
                    &line.code,
                );
            }
        }
        if let Some(guess) = arrival.service.findings[route.finding].guesses.first() {
            let _ = writeln!(out, "   - guess: {}", first_letters(&tidy(guess), 200));
        }
    }

    /// Several fields can come on different ways: the text shows the one of the first field.
    fn path_of(&self) -> String {
        match self.arrival.names().as_slice() {
            [first, _, ..] => format!(" of `{first}`"),
            _ => String::new(),
        }
    }
}

/// The functions on the way, each with the last line there.
fn path(steps: &[Step]) -> String {
    let mut parts = Vec::new();
    for (number, step) in steps.iter().enumerate() {
        let next = steps.get(number + 1);
        if next.is_none_or(|next| next.function != step.function) {
            let file = step.file.rsplit('/').next().unwrap_or("");
            let place = format!("{file}:{}", step.line);
            parts.push(match name_on_the_way(&step.function) {
                Some(name) => format!("`{name}` {place}"),
                None => place,
            });
        }
    }
    parts.join(" → ")
}

/// The name of a function without its package or file. `None`: it has no name.
fn name_on_the_way(function: &str) -> Option<String> {
    if names::is_nameless(function) {
        return None;
    }
    if names::in_file(function).is_some() {
        return Some(plain_name(function));
    }
    let name = with_package(function);
    let without_package = name.split_once('.').map(|(_, name)| name.to_string());
    Some(without_package.unwrap_or(name))
}

fn write_line(out: &mut String, title: &str, file: &str, line: u32, code: &str) {
    const MOST: usize = 150;
    let _ = write!(out, "   - {title} `{}:{line}`", short_path(file));
    if !code.is_empty() {
        let _ = write!(out, ": {}", code_span(first_letters(code, MOST)));
    }
    out.push('\n');
}

fn write_elsewhere(out: &mut String, elsewhere: &Elsewhere) {
    const MOST: usize = 3;
    if elsewhere.scanned == Some(false) {
        out.push_str("   - no other scanned service has this method: the route ends there\n");
    }
    if !elsewhere.goes_on_to.is_empty() {
        let ends = elsewhere.goes_on_to.iter().map(|end| end.in_words());
        let _ = writeln!(out, "   - there it goes on to: {}", first_of(ends, MOST));
    }
    if !elsewhere.filled_by.is_empty() {
        let field = |f: &RequestField| {
            let method = format!("`{}.{}`", f.service, f.method);
            match &f.field {
                Some(field) => format!("field `{field}` of {method}"),
                None => method,
            }
        };
        let _ = writeln!(
            out,
            "   - other services fill the field with request data: {}",
            first_of(elsewhere.filled_by.iter().map(field), MOST)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::super::ask::{from_folder, from_root};
    use super::*;

    #[test]
    fn paths_from_the_folder_of_a_service() {
        for (folder, path, from_there) in [
            ("", "app/server.go", "app/server.go"),
            ("orders/", "orders/server.go", "server.go"),
            ("orders/", "lib/log.go", "../lib/log.go"),
            ("shop/orders/", "shop/lib/log.go", "../lib/log.go"),
            ("shop/orders/", "lib/log.go", "../../lib/log.go"),
            ("orders/", "orders-api/a.go", "../orders-api/a.go"),
        ] {
            assert_eq!(from_folder(folder, path), from_there);
            assert_eq!(from_root(folder, from_there), path);
        }
        assert_eq!(from_root("orders/", "/mod/lib.go"), "/mod/lib.go");
    }

    #[test]
    fn a_version_is_forgotten_when_nobody_compares_it() {
        let temp = TempFolder::new().unwrap();
        let version = |name: &str| temp.path().join(name);
        let [old, used, new] = ["0a", "1b", "2c"].map(|two| two.repeat(20));
        for name in [&old, FILES_NOW, &used, &new, "notes"] {
            std::fs::create_dir_all(version(name).join("orders")).unwrap();
        }
        let long_ago = SystemTime::now() - KEPT - Duration::from_secs(60);
        for name in [&old, FILES_NOW, &used, "notes"] {
            let folder = std::fs::File::open(version(name)).unwrap();
            folder.set_modified(long_ago).unwrap();
        }
        touch(&version(&used));
        forget_old_versions(temp.path());
        let stays = |name: &str| version(name).exists();
        assert!(!stays(&old) && !stays(FILES_NOW));
        // the last one is no version
        assert!(stays(&used) && stays(&new) && stays("notes"));
    }

    #[test]
    fn code_cannot_end_its_span() {
        assert_eq!(code_span("a(b)"), "`a(b)`");
        assert_eq!(code_span("x := `a\tb`"), "`` x := `a b` ``");
    }
}
