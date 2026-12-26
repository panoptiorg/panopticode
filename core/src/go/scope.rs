//! Which packages are code for the engine: the service itself, its own libraries (of the same organisation, or in a
//! folder beside it), and a few packages of the standard library.

use super::tool::{self, Exit, TempFolder};
use anyhow::{bail, Context, Result};
use regex::Regex;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Small packages of the standard library that call functions of the service.
const CALL_BACK: [&str; 5] = ["bytes", "iter", "maps", "slices", "strings"];
/// Generated code and code for tests.
const SKIPPED: &str = r"(/pb($|/)|/mocks?($|/)|_mock($|/)|/mock_[^/]*($|/)|/testdata($|/))";
/// Settings of the Go tool chain that can change what a scan sees.
const GO_SETTINGS: [&str; 7] = [
    "GOVERSION",
    "GOWORK",
    "GOFLAGS",
    "GOOS",
    "GOARCH",
    "CGO_ENABLED",
    "GOEXPERIMENT",
];

/// One package of `go list -json`.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Package {
    import_path: String,
    #[serde(default)]
    standard: bool,
    /// The package is only here because another one needs it
    #[serde(default)]
    dep_only: bool,
    #[serde(default)]
    go_files: Vec<String>,
    module: Option<Module>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Module {
    path: String,
    /// go.work names its folder, or it is the service itself
    #[serde(default)]
    main: bool,
    replace: Option<Replacement>,
}

/// What `replace` in go.mod or go.work puts in the place of a module.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Replacement {
    /// Empty: a folder
    #[serde(default)]
    version: String,
}

impl Module {
    /// Its code is in a folder of this machine, and not in the module cache.
    fn is_local(&self) -> bool {
        self.main || matches!(&self.replace, Some(r) if r.version.is_empty())
    }
}

/// The import paths that the frontend reads: first the packages of the service, then the libraries.
pub fn packages(
    folder: &Path,
    leave_out: Option<&Regex>,
    limit: Duration,
    temp: &TempFolder,
) -> Result<Chosen> {
    let fields = "-json=ImportPath,Standard,DepOnly,GoFiles,Module";
    let args = ["list", "-deps", fields, "./..."];
    let list = go(folder, &args, limit, temp)?;
    if !list.ok() {
        bail!(
            "Go cannot load the modules of {}. Run `go mod download` and `go build ./...` there and repair what they report:\n{}",
            folder.display(),
            first_lines(&list.errors, 10)
        );
    }
    let packages = serde_json::Deserializer::from_str(&list.text)
        .into_iter::<Package>()
        .collect::<Result<Vec<_>, _>>()
        .context("`go list` gave output that is no JSON")?;
    choose(&packages, leave_out).with_context(|| {
        if packages.iter().any(|p| !p.dep_only) {
            format!(
                "all Go packages of {} are left out: a folder `pb`, `mock`, `mocks` or `testdata` is in their path, and \
                 a scan does not read generated code and code for tests",
                folder.display()
            )
        } else {
            format!("there is no Go package in {}", folder.display())
        }
    })
}

/// The packages that the frontend reads.
#[derive(Debug, PartialEq)]
pub struct Chosen {
    pub packages: Vec<String>,
    /// The number of packages of the service that nobody reads, because of their path
    pub left_out: usize,
}

/// None: the folder has no package of its own.
fn choose(packages: &[Package], leave_out: Option<&Regex>) -> Option<Chosen> {
    let skipped = Regex::new(SKIPPED).expect("the pattern is correct");
    let used = |p: &&Package| !skipped.is_match(&p.import_path);
    let (mut own, left_out): (Vec<&Package>, Vec<&Package>) =
        packages.iter().filter(|p| !p.dep_only).partition(used);
    own.sort_by(|a, b| a.import_path.split('/').cmp(b.import_path.split('/')));
    let module = &own.iter().find_map(|p| p.module.as_ref())?.path;
    let organisation: String = module
        .split('/')
        .take(2)
        .map(|part| format!("{part}/"))
        .collect();
    let of_service = |path: &str| {
        path == module
            || path
                .strip_prefix(module.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
    };
    let library = |p: &&Package| {
        (p.import_path.starts_with(&organisation)
            || p.module.as_ref().is_some_and(Module::is_local))
            && !of_service(&p.import_path)
            && !p.go_files.iter().any(|f| f.contains(".pb."))
            && !leave_out.is_some_and(|r| r.is_match(&p.import_path))
    };
    let needed = packages.iter().filter(|p| p.dep_only).filter(|p| {
        if p.standard {
            CALL_BACK.contains(&p.import_path.as_str())
        } else {
            library(p) && used(p)
        }
    });
    let chosen = own.iter().copied().chain(needed);
    Some(Chosen {
        packages: chosen.map(|p| p.import_path.clone()).collect(),
        left_out: left_out.len(),
    })
}

/// The version and the settings of the Go tool chain, one line for each of them.
pub fn go_settings(folder: &Path, limit: Duration, temp: &TempFolder) -> Result<String> {
    let args: Vec<&str> = std::iter::once("env").chain(GO_SETTINGS).collect();
    let o = go(folder, &args, limit, temp)?;
    if !o.ok() {
        bail!(
            "`go env` failed in {}:\n{}",
            folder.display(),
            first_lines(&o.errors, 10)
        );
    }
    Ok(o.text)
}

fn go(folder: &Path, args: &[&str], limit: Duration, temp: &TempFolder) -> Result<tool::Output> {
    let Some(program) = tool::find(Path::new("go")) else {
        bail!("there is no program `go` on the PATH. Install Go (https://go.dev/dl) and try again");
    };
    let mut command = tool::command(&program, args);
    // a stopped `go` leaves its files behind: here they go away with the folder
    command.current_dir(folder).env("TMPDIR", temp.path());
    let done = tool::output(&mut command, temp, Some(limit))?;
    if done.exit == Exit::TimeOver {
        bail!(
            "`go {}` in {} reached the time limit. Does it wait for a download? Run `go mod download` there, or give \
             more time with --minutes",
            args[0],
            folder.display()
        );
    }
    Ok(done)
}

/// The first lines of the errors of a program, without the lines about its progress.
pub fn first_lines(text: &str, count: usize) -> String {
    let written = || text.lines().filter(|l| !l.trim().is_empty());
    let mut lines: Vec<&str> = written().filter(|l| !is_progress(l)).collect();
    if lines.is_empty() {
        lines = written().collect();
    }
    let mut first = lines[..lines.len().min(count)].join("\n");
    if lines.len() > count {
        first += &format!("\n... and {} more lines", lines.len() - count);
    }
    first
}

/// `go` writes such a line for each module that it looks for or loads.
fn is_progress(line: &str) -> bool {
    let Some(text) = line.strip_prefix("go: ") else {
        return false;
    };
    ["downloading ", "extracting ", "finding ", "found "]
        .iter()
        .any(|word| text.starts_with(word))
}

/// What git knows about the code of a service.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Version {
    /// Empty when the folder is in no git repository
    pub commit: String,
    /// The files are those of the commit, and all code of the service is in the repository
    pub exact: bool,
    /// A Go file is not the one of the commit
    pub changed: bool,
    /// A hash of the Go files that git does not compare with the commit, but the compiler reads them: ignored files,
    /// often generated code, and files with the mark `skip-worktree` or `assume-unchanged`. Empty when there are none
    pub ignored: String,
    /// The folder below the root of the repository
    pub subfolder: String,
    /// The origin URL without user names, or the path of the folder
    pub project: String,
    /// The folder of the repository on this machine. Empty when the folder is in no git repository
    pub root: PathBuf,
}

impl Version {
    /// The version of the files of `commit` that a program wrote to the folder `root`, which is no repository. `self`
    /// is the version of the same service in its repository.
    pub fn of_commit(&self, commit: &str, root: &Path, go_work: &str) -> Version {
        let folder = root.join(&self.subfolder);
        Version {
            commit: commit.to_string(),
            exact: !uses_other_code(&folder, root, go_work),
            changed: false,
            ignored: String::new(),
            root: root.to_path_buf(),
            ..self.clone()
        }
    }
}

/// Reads the version of the code in `folder`. `results` is a folder that is no part of the code.
pub fn version(folder: &Path, results: &Path, go_work: &str, temp: &TempFolder) -> Result<Version> {
    let path = folder.display().to_string();
    let nothing = Version {
        project: path.clone(),
        ..Version::default()
    };
    if tool::find(Path::new("git")).is_none() {
        return Ok(nothing);
    }
    let ask = |args: &[&str]| -> Result<Option<String>> {
        let o = run_git(git(folder).args(args), temp)?;
        Ok(o.ok().then(|| o.text.trim_end_matches('\n').to_string()))
    };
    let Some(root) = ask(&["rev-parse", "--show-toplevel"])? else {
        return Ok(nothing);
    };
    let root = PathBuf::from(root);
    let commit = ask(&["rev-parse", "--verify", "--quiet", "HEAD"])?.unwrap_or_default();
    let subfolder = ask(&["rev-parse", "--show-prefix"])?.unwrap_or_default();
    let project = ask(&["remote", "get-url", "origin"])?.map_or(path, |url| without_user(&url));
    // the results of a scan can be in the repository: they are no change of the code
    let results = inside_of(results, &root).map(|p| format!(":(top,exclude,literal){p}"));
    let changes = |files: &[&str]| -> Result<Option<String>> {
        let mut status = vec!["status", "--porcelain=v2", "--"];
        status.extend(files.iter().copied().chain(results.as_deref()));
        ask(&status)
    };
    let all = changes(&[":/"])?;
    let clean = all.as_ref().is_some_and(|c| c.is_empty());
    let changed = !clean
        && (all.is_some_and(|c| c.lines().any(is_submodule))
            || changes(&GO_FILES)?.is_some_and(|c| !c.is_empty()));
    let exact = !commit.is_empty() && clean && !uses_other_code(folder, &root, go_work);
    let files = |how: &[&str]| -> Result<String> {
        let list = [&["ls-files", "-z"], how, &["--"], &GO_FILES[..]].concat();
        Ok(ask(&list)?.unwrap_or_default())
    };
    let ignored = files(&["--others", "--ignored", "--exclude-standard"])?;
    let marked = files(&["-v"])?;
    let marked = marked.split('\0').filter_map(marked_file);
    let marked = marked.filter(|name| folder.join(name).exists());
    let not_compared = ignored.split('\0').filter(|n| !n.is_empty()).chain(marked);
    Ok(Version {
        exact,
        changed: !commit.is_empty() && changed,
        ignored: digest_of(folder, not_compared.collect()),
        commit,
        subfolder,
        project,
        root,
    })
}

/// The files of a repository that Go reads, for `git`. A module cache can be in the repository too. Its folders have
/// names like `log@v1.2.0`, and their content never changes.
const GO_FILES: [&str; 6] = [
    ":(top)*.go",
    ":(top)*go.mod",
    ":(top)*go.sum",
    ":(top)*go.work",
    ":(top)*vendor/modules.txt",
    ":(top,exclude)*@v*",
];

/// Is this line of `git status --porcelain=v2` about a submodule? It has the name of the submodule, and not of the files
/// that changed there.
fn is_submodule(line: &str) -> bool {
    let parts: Vec<&str> = line.split(' ').take(3).collect();
    matches!(parts[..], ["1" | "2" | "u", _, about] if about.starts_with('S'))
}

/// The name in a line of `git ls-files -v`, when the user told git not to look for changes of this file.
fn marked_file(line: &str) -> Option<&str> {
    let (mark, name) = line.split_once(' ')?;
    let is_marked = mark == "S" || mark.starts_with(|c: char| c.is_ascii_lowercase());
    is_marked.then_some(name)
}

/// One hash for the names and the contents of these files.
fn digest_of(folder: &Path, mut names: Vec<&str>) -> String {
    if names.is_empty() {
        return String::new();
    }
    names.sort_unstable();
    let mut all = Sha256::new();
    for name in names {
        // a file that went away in the meantime is empty
        let text = std::fs::read(folder.join(name)).unwrap_or_default();
        for part in [name.as_bytes(), &text] {
            all.update((part.len() as u64).to_le_bytes());
            all.update(part);
        }
    }
    hex::encode(all.finalize())
}

/// `git` in this folder, only to read. It writes no index, starts no hook, and starts no file monitor that the settings
/// of the repository name: the repository can come from somebody else.
pub fn git(folder: &Path) -> Command {
    let mut command = Command::new("git");
    command.arg("-C").arg(folder);
    for (name, value) in tool::GIT_SETTINGS {
        command.arg("-c").arg(format!("{name}={value}"));
    }
    command.env("GIT_OPTIONAL_LOCKS", "0");
    // nobody can answer a question for a password
    command.env("GIT_TERMINAL_PROMPT", "0");
    // a git hook sets variables that point to another repository
    for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_PREFIX"] {
        command.env_remove(name);
    }
    command
}

/// The time limit for `git`. It only reads files of this machine: when it does not end, it waits for something.
const GIT_MINUTES: u64 = 10;

/// Runs a command that `git` made, to its end.
pub fn run_git(command: &mut Command, temp: &TempFolder) -> Result<tool::Output> {
    let done = tool::output(command, temp, Some(Duration::from_secs(GIT_MINUTES * 60)))?;
    if done.exit == Exit::TimeOver {
        let args = command.get_args().map(|a| a.to_string_lossy());
        let args = args.collect::<Vec<_>>().join(" ");
        bail!("this command did not end in {GIT_MINUTES} minutes: git {args}");
    }
    Ok(done)
}

/// Do these addresses name the same repository? The same one has several: `git@host:a/b.git` and `https://host/a/b`.
pub fn same_project(one: &str, other: &str) -> bool {
    let plain = |project: &str| {
        if project.starts_with('/') {
            return project.to_string();
        }
        let (scheme, rest) = project.split_once("://").unwrap_or(("", project));
        let rest = rest.rsplit_once('@').map_or(rest, |(_, rest)| rest);
        let rest = rest.trim_end_matches('/');
        let rest = rest.strip_suffix(".git").unwrap_or(rest);
        match rest.split_once(':') {
            // after the host comes a port: `ssh://git@host:22/a/b`
            Some((host, rest)) if !scheme.is_empty() => {
                format!(
                    "{host}/{}",
                    rest.split_once('/').map_or("", |(_, path)| path)
                )
            }
            Some((host, path)) => format!("{host}/{path}"),
            None => rest.to_string(),
        }
    };
    one == other || plain(one) == plain(other)
}

/// The path of `path` below `root`, when it is a real part of it.
fn inside_of(path: &Path, root: &Path) -> Option<String> {
    let real = |p: &Path| p.canonicalize().ok();
    let inside = real(path)?
        .strip_prefix(real(root)?)
        .ok()?
        .to_str()?
        .to_string();
    (!inside.is_empty()).then_some(inside)
}

/// Does Go read code that the commit of this repository does not have? go.mod and go.work can name folders outside of the
/// repository. And a folder inside can be a repository of its own: a submodule, or a clone that git ignores.
fn uses_other_code(folder: &Path, root: &Path, go_work: &str) -> bool {
    let Ok(root) = root.canonicalize() else {
        return true;
    };
    let is_here = |folder: &Path| {
        folder.canonicalize().is_ok_and(|folder| {
            let up = folder.ancestors().take_while(|f| *f != root);
            folder.starts_with(&root) && !up.into_iter().any(|f| f.join(".git").exists())
        })
    };
    let mut code = vec![folder.to_path_buf()];
    for file in [folder.join("go.mod"), PathBuf::from(go_work)] {
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        let base = file.parent().unwrap_or(folder);
        if !is_here(base) {
            return true;
        }
        let local = text.lines().filter_map(local_folder);
        code.extend(local.map(|local| base.join(local)));
    }
    code.iter().any(|f| !is_here(f) || has_repository(f))
}

/// Is a folder below this one, with packages of the same module, a repository of its own?
fn has_repository(folder: &Path) -> bool {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let folders = entries.filter(|e| e.file_type().is_ok_and(|t| t.is_dir()));
    folders.into_iter().any(|entry| {
        let (name, path) = (entry.file_name(), entry.path());
        let name = name.to_string_lossy();
        // Go does not look for packages there, and a folder with a go.mod is another module
        let is_skipped =
            name.starts_with(['.', '_']) || name == "testdata" || path.join("go.mod").exists();
        !is_skipped && (path.join(".git").exists() || has_repository(&path))
    })
}

/// The folder that a line of go.mod or go.work names: `replace a => ../b`, `use ./c`, or a line of a `use (...)` block.
fn local_folder(line: &str) -> Option<&str> {
    let line = line.split("//").next()?.trim();
    let last = match line.split_once("=>") {
        Some((_, target)) => target.trim(),
        None => line.strip_prefix("use ").unwrap_or(line).trim(),
    };
    let last = last.trim_matches(['"', '`']);
    let local =
        last == "." || last == ".." || ["./", "../", "/"].iter().any(|p| last.starts_with(p));
    local.then_some(last)
}

/// An address of a repository without the user name and the password or token.
fn without_user(url: &str) -> String {
    let url = url.trim();
    if let Some((scheme, rest)) = url.split_once("://") {
        let end = rest.find('/').unwrap_or(rest.len());
        let host = rest[..end].rsplit('@').next().unwrap_or_default();
        return format!("{scheme}://{host}{}", &rest[end..]);
    }
    // the short form of ssh: user@host:path
    match url.split_once(':') {
        Some((host, path)) if !host.contains('/') => {
            format!("{}:{path}", host.rsplit('@').next().unwrap_or_default())
        }
        _ => url.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_repository_has_several_addresses() {
        let same = [
            "git@host.example:team/shop.git",
            "https://host.example/team/shop",
            "https://bot:secret@host.example/team/shop.git/",
            "ssh://git@host.example/team/shop.git",
            "ssh://git@host.example:2222/team/shop.git",
        ];
        for other in same {
            assert!(same_project(same[0], other), "{other}");
        }
        for other in [
            "git@host.example:other/shop.git",
            "https://else.example/team/shop",
            "/code/team/shop",
            "",
        ] {
            assert!(!same_project(same[0], other), "{other}");
        }
        assert!(!same_project("/code/shop", "/code/shop.git"));
    }

    #[test]
    fn a_message_shows_the_error_and_not_the_downloads() {
        let downloads = "go: downloading a.example/x v1.0.0\ngo: downloading a.example/y v1.0.0\n";
        let error = "main.go:5:2: a.example/y@v1.0.0: not found";
        assert_eq!(first_lines(&format!("{downloads}{error}\n"), 1), error);
        assert_eq!(
            first_lines(&format!("{error}\n\n{error}\n{error}\n"), 1),
            format!("{error}\n... and 2 more lines")
        );
        assert_eq!(first_lines(downloads, 5), downloads.trim_end());
    }

    fn package(path: &str, module: &str, dep_only: bool, files: &[&str]) -> Package {
        Package {
            import_path: path.into(),
            standard: module.is_empty(),
            dep_only,
            go_files: files.iter().map(|f| f.to_string()).collect(),
            module: (!module.is_empty()).then(|| Module {
                path: module.into(),
                ..Module::default()
            }),
        }
    }

    fn sample() -> Vec<Package> {
        let own = "example.com/shop/orders";
        vec![
            package("strings", "", true, &["strings.go"]),
            package("net/http", "", true, &["server.go"]),
            package(
                "example.com/shop/log",
                "example.com/shop/log",
                true,
                &["log.go"],
            ),
            package(
                "example.com/shop/log/mocks",
                "example.com/shop/log",
                true,
                &["log.go"],
            ),
            package(
                "example.com/shop/api/v1",
                "example.com/shop/api",
                true,
                &["api.pb.go"],
            ),
            package(
                "example.com/other/x",
                "example.com/other/x",
                true,
                &["x.go"],
            ),
            package("example.com/shop/orders/db-x", own, false, &["db.go"]),
            package("example.com/shop/orders/db/sql", own, false, &["db.go"]),
            package("example.com/shop/orders/mock_db", own, false, &["db.go"]),
            package("example.com/shop/orders", own, false, &["main.go"]),
            package(
                "example.com/shop/orders-lib",
                "example.com/shop/orders-lib",
                true,
                &["l.go"],
            ),
        ]
    }

    #[test]
    fn takes_the_service_and_the_libraries_of_its_organisation() {
        let chosen = choose(&sample(), None).unwrap();
        let expected = [
            "example.com/shop/orders",
            "example.com/shop/orders/db/sql",
            "example.com/shop/orders/db-x",
            "strings",
            "example.com/shop/log",
            "example.com/shop/orders-lib",
        ];
        assert_eq!(chosen.packages, expected);
        assert_eq!(chosen.left_out, 1);
    }

    #[test]
    fn takes_the_libraries_in_folders_beside_the_service() {
        let list = r#"
            {"ImportPath": "orders", "GoFiles": ["main.go"], "Module": {"Path": "orders", "Main": true}}
            {"ImportPath": "log", "Standard": true, "DepOnly": true, "GoFiles": ["log.go"]}
            {"ImportPath": "shared/x", "DepOnly": true, "GoFiles": ["x.go"],
             "Module": {"Path": "shared", "Version": "v0.0.0", "Replace": {"Path": "../shared", "Dir": "/code/shared"}}}
            {"ImportPath": "work/y", "DepOnly": true, "GoFiles": ["y.go"], "Module": {"Path": "work", "Main": true}}
            {"ImportPath": "example.com/z", "DepOnly": true, "GoFiles": ["z.go"],
             "Module": {"Path": "example.com/z", "Replace": {"Path": "example.com/fork", "Version": "v1.0.0"}}}"#;
        let packages: Result<Vec<Package>, _> = serde_json::Deserializer::from_str(list)
            .into_iter()
            .collect();
        let chosen = choose(&packages.unwrap(), None).unwrap();
        assert_eq!(chosen.packages, ["orders", "shared/x", "work/y"]);
    }

    #[test]
    fn leaves_out_what_the_user_names() {
        let pattern = Regex::new("/log($|/)").unwrap();
        let all = choose(&sample(), Some(&pattern)).unwrap().packages;
        assert!(!all.contains(&"example.com/shop/log".to_string()));
        assert!(all.contains(&"example.com/shop/orders-lib".to_string()));
    }

    #[test]
    fn a_folder_without_packages_gives_nothing() {
        assert_eq!(choose(&[package("strings", "", true, &[])], None), None);
    }

    #[test]
    fn removes_names_and_tokens_from_an_address() {
        for (url, expected) in [
            (
                "https://me:secret@example.com/acme/shop.git",
                "https://example.com/acme/shop.git",
            ),
            (
                "https://example.com/acme/a@b.git",
                "https://example.com/acme/a@b.git",
            ),
            (
                "ssh://git@example.com:2222/acme/shop",
                "ssh://example.com:2222/acme/shop",
            ),
            ("git@example.com:acme/shop.git", "example.com:acme/shop.git"),
            ("/srv/git/shop.git", "/srv/git/shop.git"),
        ] {
            assert_eq!(without_user(url), expected);
        }
    }

    #[test]
    fn finds_local_folders_in_go_mod_and_go_work() {
        for (line, expected) in [
            (
                "replace example.com/api => ../api // generated",
                Some("../api"),
            ),
            ("\texample.com/api v1.0.0 => ./api", Some("./api")),
            ("replace example.com/api => example.com/fork v1.2.3", None),
            ("require example.com/api v1.0.0", None),
            ("use ../lib", Some("../lib")),
            ("\t.", Some(".")),
            ("go 1.26", None),
        ] {
            assert_eq!(local_folder(line), expected, "{line}");
        }
    }
}
