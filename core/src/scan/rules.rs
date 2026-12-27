//! The rule files for a scan: the public ones, which are built into the program, the own ones, and the links to
//! other services.

use super::language::Language;
use super::service::digest;
use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// One rule file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleFile {
    /// Where the user finds it; for a built-in file its name in the repository
    pub name: String,
    pub text: String,
}

/// The rules for all services of a language: the built-in files, then the own ones.
pub fn general(language: Language, own: &[PathBuf]) -> Result<Vec<RuleFile>> {
    let mut files: Vec<RuleFile> = language
        .rules()
        .iter()
        .map(|(name, text)| RuleFile {
            name: format!("rules/{}/{name}", language.name().to_lowercase()),
            text: text.to_string(),
        })
        .collect();
    for path in own {
        for file in files_of(path)? {
            files.push(read(&file)?);
        }
    }
    Ok(files)
}

/// The file itself, or all *.toml files of a folder.
fn files_of(path: &Path) -> Result<Vec<PathBuf>> {
    if !path.is_dir() {
        return Ok(vec![path.to_path_buf()]);
    }
    let context = || format!("--rules: cannot read the folder {}", path.display());
    let mut files = Vec::new();
    for entry in fs::read_dir(path).with_context(context)? {
        let file = entry.with_context(context)?.path();
        if file.extension().is_some_and(|e| e == "toml") && file.is_file() {
            files.push(file);
        }
    }
    if files.is_empty() {
        bail!("--rules: the folder {} has no *.toml file", path.display());
    }
    files.sort();
    Ok(files)
}

fn read(file: &Path) -> Result<RuleFile> {
    let name = file.display().to_string();
    let text = fs::read_to_string(file).with_context(|| format!("--rules: cannot read {name}"))?;
    toml::from_str::<toml::Table>(&text)
        .with_context(|| format!("--rules: {name} is no TOML file"))?;
    Ok(RuleFile { name, text })
}

/// Finds errors in the rules before the long part of a scan starts.
pub fn check(files: &[RuleFile]) -> Result<()> {
    // The engine resolves names of fields in the program. Here is none, and a rule without a match is no error.
    let mut nothing = flow::ir::Program::default();
    let texts: Vec<&str> = files.iter().map(|f| f.text.as_str()).collect();
    let Err(error) = flow::catalog::Catalog::parse_many(&texts, &mut nothing) else {
        return Ok(());
    };
    match numbered(&error) {
        Some((file, reason)) if file <= files.len() => {
            bail!("{} has a wrong rule: {reason}", files[file - 1].name)
        }
        // the error is about names: find the file by reading each one alone
        _ => {
            let wrong = files.iter().find(|f| {
                let alone = flow::catalog::Catalog::parse(&f.text, &mut nothing);
                alone.is_err_and(|e| e == error || e.ends_with(&error))
            });
            match wrong {
                Some(file) => bail!("{} has a wrong rule: {error}", file.name),
                None => bail!("the rules have an error: {error}"),
            }
        }
    }
}

/// The rows that are for the frontend of the language, as JSON: which functions of a program a library calls, and with
/// what. An empty text when there is none.
pub fn for_frontend(language: Language, files: &[RuleFile]) -> Result<String> {
    let mut all = flow::frontend_rows::Rows::default();
    for file in files {
        let rows = flow::frontend_rows::Rows::of(&[&file.text])
            .map_err(|error| anyhow!("{} has a wrong rule: {error}", file.name))?;
        if !rows.is_empty() && !language.reads_rows() {
            bail!(
                "{} has rows for a frontend, such as `entry`, `message` or `client`. The {} frontend cannot use them",
                file.name,
                language.name()
            );
        }
        all.add(rows);
    }
    if !language.reads_rows() {
        return Ok(String::new());
    }
    let mut out = ForFrontend {
        rows: all,
        packages: BTreeSet::new(),
        functions: BTreeSet::new(),
    };
    for file in files {
        let names = flow::frontend_rows::names(&file.text)
            .map_err(|error| anyhow!("{} has a wrong rule: {error}", file.name))?;
        if language.rules().iter().any(|(_, text)| *text == file.text) {
            let packages = names.iter().flat_map(|n| flow::frontend_rows::packages(n));
            out.packages.extend(packages.map(str::to_string));
        } else {
            out.functions.extend(names);
        }
    }
    serde_json::to_string(&out).context("the rows for the frontend")
}

/// What a frontend that reads the code of installed packages needs from the rules.
#[derive(Serialize)]
struct ForFrontend {
    #[serde(flatten)]
    rows: flow::frontend_rows::Rows,
    /// The built-in rules say what these packages do, so their code is not read.
    packages: BTreeSet<String>,
    /// The rules of the user say what these functions of packages do.
    functions: BTreeSet<String>,
}

/// The engine knows the files by number: "catalog file 3: reason".
fn numbered(error: &str) -> Option<(usize, &str)> {
    let (number, reason) = error
        .strip_prefix("catalog file ")?
        .split_once([':', ' '])?;
    let number = number.parse().ok().filter(|n| *n > 0)?;
    Some((number, reason.trim()))
}

/// What `links` knows about the calls between one service and the others.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Links {
    /// Requests to other scanned services, and their answers
    pub scanned: Vec<RuleFile>,
    /// Requests to services that are not scanned
    pub outside: Vec<RuleFile>,
}

impl Links {
    /// Reads the links of `service` from the folder that `links` writes. No file: no links.
    pub fn read(folder: &Path, service: &str) -> Result<Links> {
        let read = |kind: &str| -> Result<Vec<RuleFile>> {
            let file = folder.join(kind).join(format!("{service}.toml"));
            match fs::read_to_string(&file) {
                Ok(text) => Ok(vec![RuleFile {
                    name: file.display().to_string(),
                    text,
                }]),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
                Err(e) => Err(e).with_context(|| format!("cannot read {}", file.display())),
            }
        };
        let mut scanned = read("calls")?;
        scanned.extend(read("answers")?);
        Ok(Links {
            scanned,
            outside: read("outside")?,
        })
    }

    /// Stands for the text of all links.
    pub fn digest(&self) -> String {
        let texts = |files: &[RuleFile]| digest(files.iter().map(|f| &f.text));
        digest([texts(&self.scanned), texts(&self.outside)])
    }
}

/// Writes the files into `folder` for the engine and gives their paths in the same order.
pub fn write(files: &[RuleFile], folder: &Path) -> Result<Vec<PathBuf>> {
    fs::create_dir_all(folder).with_context(|| format!("cannot create {}", folder.display()))?;
    let write_one = |(number, file): (usize, &RuleFile)| {
        // the number keeps two files with the same name apart, and shows the order
        let name = Path::new(&file.name)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        let path = folder.join(format!("{number:02}-{name}"));
        fs::write(&path, &file.text).with_context(|| format!("cannot write {}", path.display()))?;
        Ok(path)
    };
    files.iter().enumerate().map(write_one).collect()
}

#[cfg(test)]
mod tests {
    use super::super::tool::TempFolder;
    use super::*;

    fn names(files: &[RuleFile], folder: &Path) -> Vec<String> {
        let folder = format!("{}/", folder.display());
        files.iter().map(|f| f.name.replace(&folder, "")).collect()
    }

    #[test]
    fn the_frontend_gets_the_names_that_have_rules() {
        let mut files = general(Language::TypeScript, &[]).unwrap();
        files.push(RuleFile {
            name: "own.toml".to_string(),
            text: "[[neutral]]\ncallee = \"@acme/log.info\"\n".to_string(),
        });
        let json = for_frontend(Language::TypeScript, &files).unwrap();
        let json: serde_json::Value = serde_json::from_str(&json).unwrap();
        let has = |key: &str, name: &str| json[key].as_array().unwrap().iter().any(|n| n == name);
        assert!(has("packages", "express"));
        assert!(!has("packages", "@acme/log"));
        assert!(has("functions", "@acme/log.info"));
        assert!(!has("functions", "express"));
        assert_eq!(for_frontend(Language::Go, &[]).unwrap(), "");
    }

    #[test]
    fn own_files_come_after_the_built_in_ones() {
        let temp = TempFolder::new().unwrap();
        let own = temp.path().join("own");
        fs::create_dir(&own).unwrap();
        for name in ["b.toml", "a.toml", "readme.txt"] {
            fs::write(own.join(name), "").unwrap();
        }
        let one = temp.path().join("one.toml");
        fs::write(&one, "").unwrap();
        let built_in = general(Language::Go, &[]).unwrap().len();
        let all = general(Language::Go, &[one, own]).unwrap();
        assert_eq!(
            names(&all[built_in..], temp.path()),
            ["one.toml", "own/a.toml", "own/b.toml"]
        );
    }

    #[test]
    fn an_error_names_the_file() {
        let temp = TempFolder::new().unwrap();
        let bad = temp.path().join("bad.toml");
        fs::write(&bad, "[[sink]").unwrap();
        for path in [bad, temp.path().join("missing.toml")] {
            let error = format!("{:#}", general(Language::Go, &[path.clone()]).unwrap_err());
            assert!(error.contains(&path.display().to_string()), "{error}");
        }
        let empty = temp.path().join("empty");
        fs::create_dir(&empty).unwrap();
        assert!(general(Language::Go, &[empty])
            .unwrap_err()
            .to_string()
            .contains("no *.toml file"));
    }

    #[test]
    fn a_wrong_rule_is_found_in_its_file() {
        let file = |name: &str, text: &str| RuleFile {
            name: name.into(),
            text: text.into(),
        };
        let good = file(
            "good.toml",
            "[[sink]]\ncallee = \"example.com/log.Print\"\narg = 0\nclass = \"log\"\n",
        );
        check(&[good.clone()]).unwrap();
        let bad = file(
            "bad.toml",
            "[[sink]]\ncallee = \"example.com/log.Print\"\nargument = 0\nclass = \"log\"\n",
        );
        let error = check(&[good.clone(), bad]).unwrap_err().to_string();
        assert!(
            error.contains("bad.toml") && error.contains("argument"),
            "{error}"
        );
    }

    #[test]
    fn every_kind_of_the_built_in_rules_is_in_the_list_of_kinds() {
        use crate::scan::results::{kind_of, KINDS};
        for language in Language::ALL {
            let rules = general(language, &[]).unwrap();
            let classes = crate::scan::print::rule_classes(rules.iter().map(|f| f.text.as_str()));
            assert!(!classes.is_empty());
            for class in &classes {
                assert!(KINDS.contains(&kind_of(class)), "{class}");
            }
        }
    }

    #[test]
    fn the_built_in_rules_have_no_error() {
        for language in Language::ALL {
            check(&general(language, &[]).unwrap()).unwrap();
        }
    }

    #[test]
    fn links_are_optional_and_keep_the_outside_apart() {
        let temp = TempFolder::new().unwrap();
        assert_eq!(
            Links::read(temp.path(), "orders").unwrap(),
            Links::default()
        );
        for kind in ["calls", "answers", "outside"] {
            fs::create_dir(temp.path().join(kind)).unwrap();
            fs::write(temp.path().join(kind).join("orders.toml"), kind).unwrap();
        }
        let links = Links::read(temp.path(), "orders").unwrap();
        let texts = |files: &[RuleFile]| files.iter().map(|f| f.text.clone()).collect::<Vec<_>>();
        assert_eq!(texts(&links.scanned), ["calls", "answers"]);
        assert_eq!(texts(&links.outside), ["outside"]);
    }

    #[test]
    fn writes_the_files_in_their_order() {
        let temp = TempFolder::new().unwrap();
        let file = |name: &str| RuleFile {
            name: name.into(),
            text: name.into(),
        };
        let folder = temp.path().join("rules");
        let paths = write(&[file("x/z.toml"), file("y/z.toml")], &folder).unwrap();
        assert_eq!(paths, [folder.join("00-z.toml"), folder.join("01-z.toml")]);
        assert_eq!(fs::read_to_string(&paths[1]).unwrap(), "y/z.toml");
    }
}
