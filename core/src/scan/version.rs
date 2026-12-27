//! The version of the code of a service: what git knows about its files.

use super::language::Language;
use super::tool::{self, Exit, TempFolder};
use anyhow::{bail, Result};
use sha2::{Digest, Sha256};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// What git knows about the code of a service.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Version {
    /// Empty when the folder is in no git repository
    pub commit: String,
    /// The files are those of the commit
    pub exact: bool,
    /// A file with code is not the one of the commit
    pub changed: bool,
    /// A hash of the files with code that git does not compare with the commit, but the compiler reads them: ignored
    /// files, often generated code, and files with the mark `skip-worktree` or `assume-unchanged`. Empty when there are
    /// none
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
    pub fn of_commit(&self, commit: &str, root: &Path) -> Version {
        Version {
            commit: commit.to_string(),
            exact: true,
            changed: false,
            ignored: String::new(),
            root: root.to_path_buf(),
            ..self.clone()
        }
    }
}

/// Reads the version of the code in `folder`. `results` is a folder that is no part of the code.
pub fn read(
    folder: &Path,
    results: &Path,
    language: Language,
    temp: &TempFolder,
) -> Result<Version> {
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
            || changes(language.files())?.is_some_and(|c| !c.is_empty()));
    let exact = !commit.is_empty() && clean;
    let files = |how: &[&str]| -> Result<String> {
        let mut list = [&["ls-files", "-z"], how, &["--"], language.files()].concat();
        list.extend(results.as_deref());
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

/// Is this file or folder a part of the commit of the repository `root`? A folder inside can be a repository of its own: a
/// submodule, or a clone that git ignores. `root` is a path without links.
pub fn is_part_of(path: &Path, root: &Path) -> bool {
    path.canonicalize().is_ok_and(|path| {
        let up = path.ancestors().take_while(|f| *f != root);
        path.starts_with(root) && !up.into_iter().any(|f| f.join(".git").exists())
    })
}

/// Is a folder below this one a repository of its own? `is_skipped`: the compiler reads no code of the service there.
pub fn has_repository(folder: &Path, is_skipped: fn(&str, &Path) -> bool) -> bool {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let folders = entries.filter(|e| e.file_type().is_ok_and(|t| t.is_dir()));
    folders.into_iter().any(|entry| {
        let (name, path) = (entry.file_name(), entry.path());
        !is_skipped(&name.to_string_lossy(), &path)
            && (path.join(".git").exists() || has_repository(&path, is_skipped))
    })
}

/// The path without `.` and `..`, also when nothing is there.
pub fn without_dots(path: &Path) -> PathBuf {
    let mut plain = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                plain.pop();
            }
            part => plain.push(part),
        }
    }
    plain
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
}
