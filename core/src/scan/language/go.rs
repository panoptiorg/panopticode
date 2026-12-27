//! Go: the code of a module, read by the frontend `pc-fe`. The program `go` tells which packages belong to the service:
//! the service itself, its own libraries (of the same organisation, or in a folder beside it), and a few packages of the
//! standard library.

use super::super::tool::{self, first_lines, Exit, TempFolder};
use super::super::version::{has_repository, is_part_of};
use super::super::ScanOptions;
use super::source::{self, Layout};
use super::{Frontend, Parts, Prepared, Run};
use anyhow::{bail, Context, Result};
use regex::Regex;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

pub struct Go;

const RULES: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/rules-go.rs"));
/// Exit code of the frontend: the facts are there, but the code has no API method and no call of another service.
const NO_CONTRACT: i32 = 3;
const HOW_TO_INSTALL: &str = "Install it with `go install github.com/panoptiorg/panoptife-go/cmd/pc-fe@latest` and put the folder `$(go env GOPATH)/bin` on the PATH, or name the program with --go-frontend";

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

impl Parts for Go {
    fn name(&self) -> &'static str {
        "Go"
    }

    fn markers(&self) -> &'static [&'static str] {
        &["go.mod"]
    }

    fn rules(&self) -> &'static [(&'static str, &'static str)] {
        RULES
    }

    fn files(&self) -> &'static [&'static str] {
        &GO_FILES
    }

    fn settings(
        &self,
        folder: &Path,
        _root: &Path,
        limit: Duration,
        temp: &TempFolder,
    ) -> Result<String> {
        go_settings(folder, limit, temp)
    }

    fn uses_other_code(&self, folder: &Path, root: &Path, settings: &str) -> bool {
        // the line of GOWORK
        uses_other_code(folder, root, settings.lines().nth(1).unwrap_or_default())
    }

    fn names_other_code(&self) -> &'static str {
        "go.mod"
    }

    fn frontend(&self, how: &ScanOptions) -> Result<Frontend> {
        if tool::find(Path::new("go")).is_none() {
            bail!("there is no program `go` on the PATH. Install Go (https://go.dev/dl) and try again");
        }
        let Some(program) = tool::find(&how.go_frontend) else {
            bail!(
                "there is no Go frontend `{}`. {HOW_TO_INSTALL}",
                how.go_frontend.display()
            );
        };
        Ok(Frontend {
            version: tool::file_digest(&program)?,
            program,
        })
    }

    fn command(&self, run: &Run) -> Result<Prepared> {
        let Chosen { packages, left_out } =
            packages(run.folder, run.leave_out, run.limit, run.temp)?;
        let temp = run.temp.path();
        let mut command = tool::command(run.program, ["build", "."]);
        command
            .args(["--scope", &packages.join(",")])
            .arg("--out")
            .arg(temp.join("cgf"))
            .arg("--cgstore")
            .arg(temp.join("cgstore"))
            .arg("--flow-ir")
            .arg(run.facts)
            .arg("--require-contracts")
            .env("GOMEMLIMIT", format!("{}MiB", run.memory_mb));
        let about = [
            ("packages".to_string(), packages.len().into()),
            ("left_out".to_string(), left_out.into()),
        ];
        Ok(Prepared {
            command,
            about: about.into_iter().collect(),
        })
    }

    fn warning(&self, exit_code: i32) -> Option<&'static str> {
        (exit_code == NO_CONTRACT)
            .then_some("this code has no API method and calls no other service")
    }

    fn is_wrong_program(&self, program: &Path, log: &str) -> Option<String> {
        log.contains("unknown flag: --").then(|| {
            format!(
                "the Go frontend {} is older than version 1.0.0, and this analysis needs a newer one. {HOW_TO_INSTALL}",
                program.display()
            )
        })
    }

    fn advice(&self, folder: &Path) -> String {
        format!("Does `go build ./...` work in {}? ", folder.display())
    }

    fn source_files(&self) -> &'static [&'static str] {
        &["*.go"]
    }

    fn is_own_code(&self, file: &str) -> bool {
        static OTHER: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r"(^|/)(vendor|mocks?|pb|testdata)/|\.pb\.|_mock\.go$|mock_\w+\.go$|\.gen\.go$|_easyjson\.go$",
            )
            .unwrap()
        });
        file.ends_with(".go") && !file.ends_with("_test.go") && !OTHER.is_match(file)
    }

    fn is_generated(&self, lines: &[String]) -> bool {
        lines.iter().any(|line| line.contains("Code generated"))
    }

    fn functions(&self, lines: &[String]) -> Vec<(u32, u32, String)> {
        functions(lines)
    }

    fn conditions(&self, lines: &[String], line: u32) -> Vec<String> {
        static LAYOUT: LazyLock<Layout> = LazyLock::new(|| Layout {
            indentation: |text| text.len() - text.trim_start_matches('\t').len(),
            branch: Regex::new(r"^(if|\} else|else|case|default|for|select|switch)\b").unwrap(),
            function_value: Regex::new(r"\bfunc\(").unwrap(),
            is_function: |raw| raw.starts_with("func "),
        });
        source::conditions(lines, line, &LAYOUT)
    }
}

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
fn packages(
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
            errors_of(&list.errors, 10)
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
struct Chosen {
    packages: Vec<String>,
    /// The number of packages of the service that nobody reads, because of their path
    left_out: usize,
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
fn go_settings(folder: &Path, limit: Duration, temp: &TempFolder) -> Result<String> {
    let args: Vec<&str> = std::iter::once("env").chain(GO_SETTINGS).collect();
    let o = go(folder, &args, limit, temp)?;
    if !o.ok() {
        bail!(
            "`go env` failed in {}:\n{}",
            folder.display(),
            errors_of(&o.errors, 10)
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

/// The first errors of `go`, without the lines about its progress.
fn errors_of(text: &str, most: usize) -> String {
    let errors: Vec<&str> = text.lines().filter(|l| !is_progress(l)).collect();
    if errors.iter().all(|l| l.trim().is_empty()) {
        return first_lines(text, most);
    }
    first_lines(&errors.join("\n"), most)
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

/// Does Go read code that the commit of this repository does not have? go.mod and go.work can name folders outside of the
/// repository. And a folder inside can be a repository of its own: a submodule, or a clone that git ignores.
fn uses_other_code(folder: &Path, root: &Path, go_work: &str) -> bool {
    let Ok(root) = root.canonicalize() else {
        return true;
    };
    let is_here = |folder: &Path| is_part_of(folder, &root);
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
    code.iter()
        .any(|f| !is_here(f) || has_repository(f, is_skipped))
}

/// Go does not look for packages there, and a folder with a go.mod is another module.
fn is_skipped(name: &str, folder: &Path) -> bool {
    name.starts_with(['.', '_']) || name == "testdata" || folder.join("go.mod").exists()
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

/// First and last line, and the name (`Type.Method` or `Func`) of each function of a Go file.
fn functions(lines: &[String]) -> Vec<(u32, u32, String)> {
    static FUNCTION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^func (?:\((?:\w+ )?\*?(\w+)(?:\[[^\]]*\])?\) )?(\w+)").unwrap()
    });
    let mut found = Vec::new();
    let mut number = 0;
    while number < lines.len() {
        let Some(m) = FUNCTION.captures(&lines[number]) else {
            number += 1;
            continue;
        };
        let head = lines[number].trim_end();
        let is_one_line =
            head.ends_with('}') && head.matches('{').count() == head.matches('}').count();
        let mut last = number;
        if !is_one_line {
            let end = lines[number + 1..]
                .iter()
                .position(|line| line.starts_with('}'));
            last = end.map_or(lines.len() - 1, |end| number + 1 + end);
        }
        let ty = m
            .get(1)
            .map_or(String::new(), |ty| format!("{}.", ty.as_str()));
        found.push((number as u32 + 1, last as u32 + 1, format!("{ty}{}", &m[2])));
        number = last + 1;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_shows_the_error_and_not_the_downloads() {
        let downloads = "go: downloading a.example/x v1.0.0\ngo: downloading a.example/y v1.0.0\n";
        let error = "main.go:5:2: a.example/y@v1.0.0: not found";
        assert_eq!(errors_of(&format!("{downloads}{error}\n"), 1), error);
        assert_eq!(
            errors_of(&format!("{error}\n\n{error}\n{error}\n"), 1),
            format!("{error}\n... and 2 more lines")
        );
        assert_eq!(errors_of(downloads, 5), downloads.trim_end());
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
