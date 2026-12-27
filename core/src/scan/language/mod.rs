//! Everything that depends on the language of the code. The commands ask a `Language`, and do not know which one it is.
//!
//! A new language needs one more file here with a `Parts`, one line in `Language::parts`, and a folder with rules.

mod go;
mod source;
mod typescript;

use super::tool::TempFolder;
use super::ScanOptions;
use anyhow::{bail, Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// The language of a service.
#[derive(
    clap::ValueEnum,
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    /// Go
    // a result without a language is from a program that knew only Go
    #[default]
    Go,
    /// TypeScript, JavaScript, Svelte and JSX
    #[value(name = "typescript")]
    TypeScript,
}

/// What the commands ask about a language.
pub trait Parts {
    /// The name for people.
    fn name(&self) -> &'static str;

    /// A folder with one of these files is a service.
    fn markers(&self) -> &'static [&'static str];

    /// The built-in rules: name and text of each file.
    fn rules(&self) -> &'static [(&'static str, &'static str)];

    // ---- the version of the code

    /// The files of a repository that the frontend reads, for `git`.
    fn files(&self) -> &'static [&'static str];

    /// What is outside of the repository and can change the result of a scan. `root`: the folder of the repository, or
    /// empty.
    fn settings(
        &self,
        folder: &Path,
        root: &Path,
        limit: Duration,
        temp: &TempFolder,
    ) -> Result<String>;

    /// Does the service use code that the commit of its repository does not have? `settings`: the answer of `settings`.
    fn uses_other_code(&self, folder: &Path, root: &Path, settings: &str) -> bool;

    /// The files that can name code outside of the repository, for a message.
    fn names_other_code(&self) -> &'static str;

    /// Gives the files of a commit in the folder `copy` what they need from the repository in the folder `root`, and
    /// what no commit has. `subfolder`: the folder of the service.
    fn complete(&self, _root: &Path, _copy: &Path, _subfolder: &str) -> Result<()> {
        Ok(())
    }

    // ---- the frontend

    /// Finds the frontend, and says how to install what is missing.
    fn frontend(&self, how: &ScanOptions) -> Result<Frontend>;

    /// The command that writes the facts of a service. An error: there can be no result for this code.
    fn command(&self, run: &Run) -> Result<Prepared>;

    /// The frontend wrote the facts with this exit code, but there is something to say about the code.
    fn warning(&self, _exit_code: i32) -> Option<&'static str> {
        None
    }

    /// Why this program cannot be the frontend, by the end of its log.
    fn is_wrong_program(&self, _program: &Path, _log: &str) -> Option<String> {
        None
    }

    /// What to try when the frontend failed: one sentence and a space, or nothing.
    fn advice(&self, _folder: &Path) -> String {
        String::new()
    }

    /// The command that installs the packages of the service, when they are not there and the result is poor without them.
    fn missing_packages(&self, _folder: &Path, _root: &Path) -> Option<&'static str> {
        None
    }

    /// The files with a syntax error, each with its line, that the log of the frontend names.
    fn broken_files(&self, _log: &str) -> Vec<String> {
        Vec::new()
    }

    /// The files that say which packages belong to a commit, when the two versions of a comparison share the installed
    /// packages.
    fn lock_files(&self) -> &'static [&'static str] {
        &[]
    }

    /// Does the frontend use the rows of the rules about functions that a library calls?
    fn reads_rows(&self) -> bool {
        false
    }

    // ---- the source code

    /// The files with source code, for `git`.
    fn source_files(&self) -> &'static [&'static str];

    /// Is it a file with source code?
    fn is_source(&self, file: &str) -> bool {
        let endings = self.source_files().iter();
        endings
            .filter_map(|pattern| pattern.strip_prefix('*'))
            .any(|ending| file.ends_with(ending))
    }

    /// Is it a file that people write, and no test?
    fn is_own_code(&self, file: &str) -> bool;

    /// Did a tool write this file? The first lines say it.
    fn is_generated(&self, lines: &[String]) -> bool;

    /// First and last line, and the name (`Type.Method` or `Func`) of each function of a file. No name: a statement that
    /// has functions without a name, for example a handler that the code gives to a web framework.
    fn functions(&self, lines: &[String]) -> Vec<(u32, u32, String)>;

    /// The conditions around a line, from the outside to the inside.
    fn conditions(&self, lines: &[String], line: u32) -> Vec<String>;
}

pub use source::statement;

/// The program that turns code into facts.
pub struct Frontend {
    pub program: PathBuf,
    /// Another text for another version of the program
    pub version: String,
}

/// What a frontend gets for one service.
pub struct Run<'a> {
    pub program: &'a Path,
    pub folder: &'a Path,
    /// The frontend makes this folder, with one or more `*.pb` files
    pub facts: &'a Path,
    pub leave_out: Option<&'a Regex>,
    /// The rows of the rules that are for the frontend, as JSON
    pub rows: &'a str,
    pub memory_mb: u64,
    pub limit: Duration,
    pub temp: &'a TempFolder,
}

/// A frontend that is ready to start.
pub struct Prepared {
    pub command: Command,
    /// More for the key `frontend` of `scan.json`
    pub about: Map<String, Value>,
}

impl std::ops::Deref for Language {
    type Target = dyn Parts;

    fn deref(&self) -> &Self::Target {
        self.parts()
    }
}

impl Language {
    pub const ALL: [Language; 2] = [Language::Go, Language::TypeScript];

    fn parts(self) -> &'static dyn Parts {
        match self {
            Language::Go => &go::Go,
            Language::TypeScript => &typescript::TypeScript,
        }
    }

    /// Is there a service of this language in the folder?
    pub fn is_in(self, folder: &Path) -> bool {
        self.markers().iter().any(|f| folder.join(f).is_file())
    }

    /// The files that make a folder a service of this language: `package.json or tsconfig.json`.
    pub fn marker_names(self) -> String {
        self.markers().join(" or ")
    }

    /// The language of the service in a folder. A Go service can have a package.json too, for its tools or its pages: it
    /// is Go.
    pub fn of(folder: &Path) -> Option<Language> {
        Language::ALL.into_iter().find(|l| l.is_in(folder))
    }
}

/// The absolute path of the folder of a service, and its language. `language`: what the user wants.
pub fn service_folder(folder: &Path, language: Option<Language>) -> Result<(PathBuf, Language)> {
    let path = folder
        .canonicalize()
        .with_context(|| format!("cannot open the folder {}", folder.display()))?;
    if let Some(language) = language {
        if !language.is_in(&path) {
            bail!(
                "{} has no {} file, so it is no {} service",
                folder.display(),
                language.marker_names(),
                language.name()
            );
        }
        return Ok((path, language));
    }
    let Some(language) = Language::of(&path) else {
        bail!(
            "{} has no go.mod file, and no package.json or tsconfig.json file. Give the folder of a Go module or of a \
             TypeScript project",
            folder.display()
        );
    };
    Ok((path, language))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_in_the_folder_tells_the_language() {
        for (files, language) in [
            (&["go.mod"][..], Some(Language::Go)),
            (&["package.json"], Some(Language::TypeScript)),
            (&["tsconfig.json"], Some(Language::TypeScript)),
            (&["package.json", "go.mod"], Some(Language::Go)),
            (&["main.go", "index.ts"], None),
        ] {
            let temp = TempFolder::new().unwrap();
            for file in files {
                std::fs::write(temp.path().join(file), "").unwrap();
            }
            assert_eq!(Language::of(temp.path()), language, "{files:?}");
        }
    }

    #[test]
    fn a_result_names_its_language() {
        for (language, text) in [
            (Language::Go, "\"go\""),
            (Language::TypeScript, "\"typescript\""),
        ] {
            assert_eq!(serde_json::to_string(&language).unwrap(), text);
        }
    }
}
