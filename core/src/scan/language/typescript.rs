//! TypeScript, JavaScript, Svelte and JSX: a project with a package.json or a tsconfig.json, read by the frontend
//! `pc-fe-ts`, a program for Node.js. The compiler knows the types of a library only when its package is installed, so
//! the folders `node_modules` are a part of the input of a scan.

use super::super::service::digest;
use super::super::tool::{self, file_digest, first_lines, TempFolder};
use super::super::version::{has_repository, is_part_of, without_dots};
use super::super::ScanOptions;
use super::source::{self, Layout};
use super::{Frontend, Parts, Prepared, Run};
use anyhow::{bail, Context, Result};
use regex::Regex;
use serde_json::Map;
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

pub struct TypeScript;

const RULES: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/rules-typescript.rs"));
const HOW_TO_INSTALL: &str = "See https://github.com/panoptiorg/panoptife-ts#install, and put the program on the PATH or name it with --ts-frontend";

/// The files of a repository that the frontend reads, for `git`. JSON: package.json, tsconfig.json, the lock files, and
/// data that code imports. The state of the installed packages has its own digest.
const FILES: [&str; 14] = [
    ":(top)*.ts",
    ":(top)*.tsx",
    ":(top)*.mts",
    ":(top)*.cts",
    ":(top)*.js",
    ":(top)*.jsx",
    ":(top)*.mjs",
    ":(top)*.cjs",
    ":(top)*.svelte",
    ":(top)*.vue",
    ":(top)*.graphql",
    ":(top)*.gql",
    ":(top)*.json",
    ":(top,exclude,glob)**/node_modules/**",
];

/// The folder of the installed packages.
const PACKAGES: &str = "node_modules";
/// The files of npm, pnpm and yarn about the packages that are installed now.
const STATES: [&str; 3] = [".package-lock.json", ".modules.yaml", ".yarn-state.yml"];

/// The files of the package managers with the exact version of each package.
const LOCKS: [&str; 4] = [
    "package-lock.json",
    "npm-shrinkwrap.json",
    "pnpm-lock.yaml",
    "yarn.lock",
];

impl Parts for TypeScript {
    fn name(&self) -> &'static str {
        "TypeScript"
    }

    fn markers(&self) -> &'static [&'static str] {
        &["package.json", "tsconfig.json"]
    }

    fn rules(&self) -> &'static [(&'static str, &'static str)] {
        RULES
    }

    fn files(&self) -> &'static [&'static str] {
        &FILES
    }

    fn reads_rows(&self) -> bool {
        true
    }

    fn settings(
        &self,
        folder: &Path,
        root: &Path,
        _limit: Duration,
        _temp: &TempFolder,
    ) -> Result<String> {
        Ok(installed(folder, root))
    }

    fn uses_other_code(&self, folder: &Path, root: &Path, _settings: &str) -> bool {
        uses_other_code(folder, root)
    }

    fn names_other_code(&self) -> &'static str {
        "package.json or tsconfig.json"
    }

    fn complete(&self, root: &Path, copy: &Path, subfolder: &str) -> Result<()> {
        link_packages(root, copy, subfolder).context("cannot link the installed packages")
    }

    fn frontend(&self, how: &ScanOptions) -> Result<Frontend> {
        let Some(program) = tool::find(&how.ts_frontend) else {
            bail!(
                "there is no TypeScript frontend `{}`. {HOW_TO_INSTALL}",
                how.ts_frontend.display()
            );
        };
        let version = version_of(&program)?;
        Ok(Frontend { program, version })
    }

    fn command(&self, run: &Run) -> Result<Prepared> {
        let mut command = tool::command(run.program, ["facts"]);
        command.arg(run.folder).arg("--out").arg(run.facts);
        if let Some(pattern) = run.leave_out {
            command.args(["--leave-out", pattern.as_str()]);
        }
        if !run.rows.is_empty() {
            let file = run.temp.path().join("rows.json");
            fs::write(&file, run.rows).context("cannot write the rows for the frontend")?;
            command.arg("--rows").arg(file);
        }
        // the last one counts, and the user can need the other options
        let options = std::env::var("NODE_OPTIONS").unwrap_or_default();
        let options = format!("{options} --max-old-space-size={}", run.memory_mb);
        command.env("NODE_OPTIONS", options.trim_start());
        Ok(Prepared {
            command,
            about: Map::new(),
        })
    }

    fn is_wrong_program(&self, program: &Path, log: &str) -> Option<String> {
        log.contains("unknown command").then(|| {
            format!(
                "the TypeScript frontend {} does not know the command `facts`: this analysis needs a newer one. \
                 {HOW_TO_INSTALL}",
                program.display()
            )
        })
    }

    fn missing_packages(&self, folder: &Path, root: &Path) -> Option<&'static str> {
        let is_installed = up_to(folder, root).any(|f| f.join(PACKAGES).is_dir());
        let has_all = is_installed || !up_to(folder, root).any(needs_packages);
        (!has_all).then(|| how_to_install(folder, root))
    }

    /// `src/a.ts:4:18: syntax error: ')' expected.`
    fn broken_files(&self, log: &str) -> Vec<String> {
        let places = log
            .lines()
            .filter_map(|line| Some(line.split_once(": syntax error: ")?.0));
        let short = |place: &str| {
            // the file and the line, without the column
            let mut parts = place.splitn(3, ':');
            let (file, line) = (parts.next()?, parts.next()?);
            Some(format!("{file}:{line}"))
        };
        places.filter_map(short).collect()
    }

    fn lock_files(&self) -> &'static [&'static str] {
        &LOCKS
    }

    fn source_files(&self) -> &'static [&'static str] {
        &[
            "*.ts", "*.tsx", "*.mts", "*.cts", "*.js", "*.jsx", "*.mjs", "*.cjs", "*.svelte",
            "*.vue",
        ]
    }

    fn is_own_code(&self, file: &str) -> bool {
        static OTHER: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r"(?x)
                (^|/)(node_modules|dist|build|coverage|vendor|__tests__|__mocks__|\.svelte-kit|\.next)/
                |\.(test|spec|d|gen|generated|min|stories)\.\w+$
                |\.d\.\w+\.ts$",
            )
            .unwrap()
        });
        self.is_source(file) && !OTHER.is_match(file)
    }

    fn is_generated(&self, lines: &[String]) -> bool {
        static MARK: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?i)code generated|@generated|auto-?generated|do not edit").unwrap()
        });
        lines.iter().any(|line| MARK.is_match(line))
    }

    fn functions(&self, lines: &[String]) -> Vec<(u32, u32, String)> {
        let mut found = Vec::new();
        let code = without_long_texts(lines);
        let scripts = scripts(&code);
        for &(first, end) in &scripts {
            functions_in(&code, first, end, "", &mut found);
        }
        if scripts != [(0, lines.len())] {
            add_the_rest(&code, &mut found);
        }
        found
    }

    fn conditions(&self, lines: &[String], line: u32) -> Vec<String> {
        static LAYOUT: LazyLock<Layout> = LazyLock::new(|| {
            Layout {
            indentation,
            branch: Regex::new(
                r"^(if|\} else|else|case|default|for|while|do|switch|\} catch|catch|\{[#:](if|else|each|await|then|catch))\b",
            )
            .unwrap(),
            function_value: Regex::new(r"\bfunction\b|=>").unwrap(),
            is_function,
        }
        });
        source::conditions(&with_whole_heads(without_long_texts(lines)), line, &LAYOUT)
    }
}

// ---- the frontend

/// The program is a small script, and its code is in the folder `dist` of its package.
fn version_of(program: &Path) -> Result<String> {
    let temp = TempFolder::new()?;
    let limit = Some(Duration::from_secs(60));
    let said = tool::output(&mut tool::command(program, ["--version"]), &temp, limit)?;
    if !said.ok() {
        bail!(
            "the TypeScript frontend {} does not start. It needs Node.js 22 or later. `--version` {}:\n{}",
            program.display(),
            said.exit,
            first_lines(&said.errors, 5)
        );
    }
    // the name on the PATH is often a link into the package
    let script = program.canonicalize().context("the TypeScript frontend")?;
    let mut parts = vec![said.text, file_digest(&script)?];
    let code = script.parent().and_then(Path::parent);
    if let Some(code) = code.map(|package| package.join("dist")) {
        for file in files_below(&code) {
            parts.push(file.display().to_string());
            parts.push(file_digest(&file)?);
        }
    }
    Ok(digest(parts))
}

/// All files below a folder, sorted. No folder: no files.
fn files_below(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => found.extend(files_below(&entry.path())),
            Ok(kind) if kind.is_file() => found.push(entry.path()),
            _ => {}
        }
    }
    found.sort();
    found
}

// ---- the installed packages

/// The folder and the ones above it, up to the root of the repository. Without a repository: up to the top.
fn up_to<'a>(folder: &'a Path, root: &'a Path) -> impl Iterator<Item = &'a Path> {
    let is_inside = !root.as_os_str().is_empty() && folder.starts_with(root);
    let above = folder.ancestors();
    above.take_while(move |f| !is_inside || f.starts_with(root))
}

/// Stands for the packages that are installed for the service.
fn installed(folder: &Path, root: &Path) -> String {
    let mut parts = Vec::new();
    for (level, folder) in up_to(folder, root).enumerate() {
        let packages = folder.join(PACKAGES);
        if !packages.is_dir() {
            continue;
        }
        parts.push(level.to_string().into_bytes());
        for name in STATES {
            if let Ok(text) = fs::read(packages.join(name)) {
                parts.extend([name.as_bytes().to_vec(), text]);
            }
        }
    }
    digest(parts)
}

/// Does the package.json of the folder name a package?
fn needs_packages(folder: &Path) -> bool {
    static NAMED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#""(?:\w+D|d)ependencies"\s*:\s*\{\s*""#).unwrap());
    let text = fs::read_to_string(folder.join("package.json")).unwrap_or_default();
    NAMED.is_match(&text)
}

/// The command that installs exactly the packages of the lock file. No package can start a program with it.
fn how_to_install(folder: &Path, root: &Path) -> &'static str {
    for folder in up_to(folder, root) {
        if folder.join("pnpm-lock.yaml").is_file() {
            return "pnpm install --frozen-lockfile --ignore-scripts";
        }
        if let Ok(lock) = fs::read_to_string(folder.join("yarn.lock")) {
            // the lock file of version 2 and later has a part about itself
            return match lock.contains("__metadata:") {
                true => "yarn install --immutable --mode=skip-build",
                false => "yarn install --frozen-lockfile --ignore-scripts",
            };
        }
        let locks = ["package-lock.json", "npm-shrinkwrap.json"];
        if locks.iter().any(|lock| folder.join(lock).is_file()) {
            return "npm ci --ignore-scripts";
        }
    }
    // `npm ci` does nothing without a lock file
    "npm install --ignore-scripts"
}

/// Gives the files of a commit in the folder `copy` the packages that are installed in the repository `root`. A package
/// of the repository itself (a workspace) is a link there: in the copy, it leads to the code of the commit.
fn link_packages(root: &Path, copy: &Path, subfolder: &str) -> io::Result<()> {
    let root = root.canonicalize()?;
    let mut todo: Vec<PathBuf> = Path::new(subfolder)
        .ancestors()
        .map(Path::to_path_buf)
        .collect();
    let mut seen = BTreeSet::new();
    while let Some(folder) = todo.pop() {
        let from = root.join(&folder).join(PACKAGES);
        let to = copy.join(&folder).join(PACKAGES);
        let is_new = seen.insert(folder.clone());
        // a commit can have its packages itself
        if is_new && from.is_dir() && copy.join(&folder).is_dir() && !to.exists() {
            link_all(&from, &to, &root, copy, &mut todo)?;
        }
    }
    Ok(())
}

/// Links each entry of the folder `from` into the new folder `to`. `own` gets the packages of the repository itself.
fn link_all(
    from: &Path,
    to: &Path,
    root: &Path,
    copy: &Path,
    own: &mut Vec<PathBuf>,
) -> io::Result<()> {
    fs::create_dir(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let (path, place) = (entry.path(), to.join(entry.file_name()));
        let is_scope = entry.file_name().to_string_lossy().starts_with('@');
        if is_scope && entry.file_type()?.is_dir() {
            link_all(&path, &place, root, copy, own)?;
            continue;
        }
        let Ok(real) = path.canonicalize() else {
            continue; // a link that leads nowhere
        };
        match real.strip_prefix(root) {
            Ok(folder) if !is_installed(folder) => {
                symlink(copy.join(folder), &place)?;
                own.push(folder.to_path_buf());
            }
            _ => symlink(&real, &place)?,
        }
    }
    Ok(())
}

/// Is it the path of an installed package, and not of code of the repository?
fn is_installed(path: &Path) -> bool {
    path.components()
        .any(|part| part == Component::Normal(PACKAGES.as_ref()))
}

// ---- code that is not in the commit

/// Does the frontend read code that the commit of this repository does not have? package.json can name a folder as a
/// package, tsconfig.json can name any file, and `npm link` puts a link to any folder into `node_modules`. And a folder
/// inside of the repository can be a repository of its own.
fn uses_other_code(folder: &Path, root: &Path) -> bool {
    let (Ok(root), Ok(folder)) = (root.canonicalize(), folder.canonicalize()) else {
        return true;
    };
    let mut code = named_paths(&folder);
    code.extend(linked_packages(&folder, &root));
    let is_other = |path: &PathBuf| match path.exists() {
        true => !is_part_of(path, &root),
        // for example a folder that a build makes
        false => !path.starts_with(&root),
    };
    !is_part_of(&folder, &root) || has_repository(&folder, is_skipped) || code.iter().any(is_other)
}

/// Nobody reads the folders of tools, and an installed package is no code of the service.
fn is_skipped(name: &str, _folder: &Path) -> bool {
    name.starts_with('.') || name == PACKAGES
}

/// The paths in package.json and tsconfig*.json that can leave the folder. A tsconfig.json can have comments, so this
/// looks only at the texts between quotes.
fn named_paths(folder: &Path) -> Vec<PathBuf> {
    static PACKAGE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#""(?:file|link|portal):([^"]+)""#).unwrap());
    static SETTING: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#""((?:\./)*\.\.(?:/[^"*]*)?)[^"]*""#).unwrap());
    let mut found = Vec::new();
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let pattern = match &*name {
            "package.json" => &PACKAGE,
            name if name.starts_with("tsconfig") && name.ends_with(".json") => &SETTING,
            _ => continue,
        };
        let text = fs::read_to_string(entry.path()).unwrap_or_default();
        let paths = pattern.captures_iter(&text);
        found.extend(paths.map(|path| without_dots(&folder.join(&path[1]))));
    }
    found
}

/// The folders with code that the links in `node_modules` lead to. pnpm links the installed packages too: these are not
/// here.
fn linked_packages(folder: &Path, root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut todo: Vec<PathBuf> = up_to(folder, root).map(|f| f.join(PACKAGES)).collect();
    while let Some(packages) = todo.pop() {
        for entry in fs::read_dir(&packages).into_iter().flatten().flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() && entry.file_name().to_string_lossy().starts_with('@') {
                todo.push(entry.path());
            } else if kind.is_symlink() {
                let real = entry.path().canonicalize().ok();
                found.extend(real.filter(|real| real.is_dir() && !is_installed(real)));
            }
        }
    }
    found
}

// ---- the source code

fn indentation(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

static FUNCTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:export\s+)?(?:default\s+)?(?:async\s+)?function\b\s*\*?\s*([\w$]*)").unwrap()
});
static CLASS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:export\s+)?(?:default\s+)?(?:abstract\s+)?class\b\s*([\w$]*)").unwrap()
});
/// A variable, or the default export
static VARIABLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:export\s+)?(?:(?:const|let|var)\s+([\w$]+)|default\b)").unwrap()
});
/// A method of a class or of an object, or a call, or a branch: `is_method` knows the difference
static METHOD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:(?:public|private|protected|static|override|async)\s+)*\*?\s*((?:[gs]et\s+)?#?[\w$]+)\??\s*(?:<[^(]*>)?\(",
    )
    .unwrap()
});
/// A field of a class (`name = `, `name: Type = `) or of an object (`name: `)
static FIELD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"^(?:(?:public|private|protected|static|override|readonly)\s+)*["']?(#?[\w$-]+)["']?[?!]?\s*[:=]"#,
    )
    .unwrap()
});

/// `exports.save = `, `module.exports = `, `Cart.prototype.add = `, and the function after it can have a name of its own
static ASSIGNED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^[\w$]+(?:\.[\w$]+)*\.([\w$]+)\s*=\s*(?:(?:async\s+)?function\b\s*\*?\s*([\w$]+))?",
    )
    .unwrap()
});
/// `@Get(':id')`, also before the code of the same line
static DECORATOR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^@[\w$.]+(?:\((?:[^()]|\([^()]*\))*\))?\s*").unwrap());

/// The line without its decorators.
fn without_decorators(mut text: &str) -> &str {
    while let Some(found) = DECORATOR.find(text) {
        text = &text[found.end()..];
    }
    text
}

/// The name of the method that starts in this line of a class or of an object.
fn method(text: &str) -> Option<&str> {
    let name = METHOD.captures(text)?.get(1)?.as_str();
    let is_other = [
        "if", "for", "while", "switch", "catch", "with", "return", "function",
    ];
    (!is_other.contains(&name)).then_some(name)
}

/// Does a function with a name start in this line, at any depth? A call can look like a method, but only a method has its
/// body after the parentheses.
fn is_function(raw: &str) -> bool {
    static BODY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\)\s*(:[^=]*)?\{$").unwrap());
    static ARROW: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?x)^(?:
                # a variable, a field of a class, a part of `exports`
                (?:(?:export|const|let|var|public|private|protected|static|override|readonly)\s+)*[\w$\#.]+\s*(?::[^=]*)?=
                # a field of an object
                |["']?[\w$-]+["']?\s*:
            )\s*(?:async\s*)?(?:function\b|(?:<[^(]*>)?\([^()]*\)[^=()]*=>|[\w$]+\s*=>)"#,
        )
        .unwrap()
    });
    let text = without_decorators(raw.trim());
    // code that gives a function to a library at the top of the file: the function has nothing around it
    if indentation(raw) == 0 && has_function(text) {
        return true;
    }
    let is_method = || method(text).is_some() && !has_function(text) && BODY.is_match(text);
    FUNCTION.is_match(text) || ARROW.is_match(text) || is_method()
}

fn has_function(text: &str) -> bool {
    static VALUE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bfunction\b|=>").unwrap());
    VALUE.is_match(text)
}

/// The code with empty lines in place of the lines that begin inside of a text between backticks or of a comment: their
/// indentation says nothing.
fn without_long_texts(lines: &[String]) -> Vec<String> {
    let mut inside = Inside::default();
    let without = |line: &String| {
        let is_text = inside.is_text();
        inside.read(line);
        if is_text {
            String::new()
        } else {
            line.clone()
        }
    };
    lines.iter().map(without).collect()
}

/// What is open at the end of a line.
#[derive(Default)]
struct Inside {
    in_comment: bool,
    /// For each open text between backticks: the number of the open braces of its `${`. 0: the place is in the text
    texts: Vec<usize>,
}

impl Inside {
    fn is_text(&self) -> bool {
        self.in_comment || self.texts.last() == Some(&0)
    }

    fn read(&mut self, line: &str) {
        let mut rest = line;
        while let Some(first) = rest.chars().next() {
            let length = if self.in_comment {
                self.in_comment = !rest.starts_with("*/");
                if self.in_comment {
                    first.len_utf8()
                } else {
                    2
                }
            } else if self.is_text() {
                self.read_text(rest)
            } else {
                let Some(length) = self.read_code(rest) else {
                    return;
                };
                length
            };
            rest = rest.get(length..).unwrap_or("");
        }
    }

    /// Reads one sign of a text between backticks, and gives its length.
    fn read_text(&mut self, rest: &str) -> usize {
        if rest.starts_with("${") {
            self.texts.pop();
            self.texts.push(1);
            return 2;
        }
        if rest.starts_with('`') {
            self.texts.pop();
        }
        let sign = if rest.starts_with('\\') { 2 } else { 1 };
        rest.chars().take(sign).map(char::len_utf8).sum()
    }

    /// Reads one sign or one short text of the code. `None`: the rest of the line is a comment.
    fn read_code(&mut self, rest: &str) -> Option<usize> {
        if rest.starts_with("//") {
            return None;
        }
        if rest.starts_with("/*") {
            self.in_comment = true;
            return Some(2);
        }
        let first = rest.chars().next()?;
        match first {
            '`' => self.texts.push(0),
            '{' => self
                .texts
                .last_mut()
                .into_iter()
                .for_each(|open| *open += 1),
            '}' => self
                .texts
                .last_mut()
                .into_iter()
                .for_each(|open| *open -= 1),
            // a word like `don't` in the text of a page has no second quote
            '"' | '\'' => return Some(short_text(rest, first).unwrap_or(1)),
            _ => {}
        }
        Some(first.len_utf8())
    }
}

/// The length of the text between quotes at the start of `rest`.
fn short_text(rest: &str, quote: char) -> Option<usize> {
    let mut is_escaped = false;
    for (at, sign) in rest.char_indices().skip(1) {
        match sign {
            _ if is_escaped => is_escaped = false,
            '\\' => is_escaped = true,
            sign if sign == quote => return Some(at + 1),
            _ => {}
        }
    }
    None
}

/// The head of a branch or a function can take more than one line, and then it ends in a line like `) {`. This line gets
/// the whole head.
fn with_whole_heads(mut lines: Vec<String>) -> Vec<String> {
    for number in 0..lines.len() {
        let text = lines[number].trim();
        if !text.starts_with(')') || !text.ends_with('{') {
            continue;
        }
        let depth = indentation(&lines[number]);
        let is_first = |line: &&String| !line.trim().is_empty() && indentation(line) <= depth;
        let above = lines[..number].iter().rev();
        let Some(length) = above.clone().position(|line| is_first(&line)) else {
            continue;
        };
        let parts = lines[number - length - 1..=number].iter();
        let whole = parts.map(|line| line.trim()).collect::<Vec<_>>().join(" ");
        lines[number] = format!("{}{whole}", " ".repeat(depth));
    }
    lines
}

/// The parts of a file with code: first line, and the line after the last one. A component of Svelte or Vue has them
/// between `<script>` and `</script>`, all other files are code from the start to the end.
fn scripts(lines: &[String]) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut first = None;
    for (number, line) in lines.iter().enumerate() {
        if line.starts_with("<script") {
            first = Some(number + 1);
        } else if line.starts_with("</script") {
            found.extend(first.take().map(|first| (first, number)));
        }
    }
    if found.is_empty() {
        found.push((0, lines.len()));
    }
    found
}

/// All code of a component runs, also the page itself. The parts between its functions have no name.
fn add_the_rest(lines: &[String], found: &mut Vec<(u32, u32, String)>) {
    let mut rest: Vec<(u32, u32, String)> = Vec::new();
    for (number, line) in (1u32..).zip(lines) {
        let is_known = |(first, last, _): &(u32, u32, String)| (*first..=*last).contains(&number);
        if line.trim().is_empty() || found.iter().any(is_known) {
            continue;
        }
        match rest.last_mut() {
            Some((_, last, _)) if *last + 1 == number => *last = number,
            _ => rest.push((number, number, String::new())),
        }
    }
    found.append(&mut rest);
}

/// Finds the functions in the lines from `first` to before `end`. `owner`: the class or the object around them.
fn functions_in(
    lines: &[String],
    first: usize,
    end: usize,
    owner: &str,
    found: &mut Vec<(u32, u32, String)>,
) {
    let mut number = first;
    while number < end {
        let text = without_decorators(lines[number].trim());
        if text.is_empty() || ["//", "/*", "*"].iter().any(|c| text.starts_with(c)) {
            number += 1;
            continue;
        }
        let last = last_line(lines, number, end);
        let mut add = |name: &str| {
            let name = match owner {
                "" => name.to_string(),
                owner => format!("{owner}.{name}"),
            };
            found.push((number as u32 + 1, last as u32 + 1, name));
        };
        let has_code = || lines[number..=last].iter().any(|line| has_function(line));
        if !owner.is_empty() {
            let field = || FIELD.captures(text).filter(|_| has_code());
            if let Some(name) = method(text) {
                add(name);
            } else if let Some(field) = field() {
                add(&field[1]);
            }
        } else if let Some(m) = FUNCTION.captures(text) {
            add(name_or_default(&m[1]));
        } else if let Some(m) = CLASS.captures(text) {
            functions_in(lines, number + 1, last, name_or_default(&m[1]), found);
        } else if let Some(m) = VARIABLE.captures(text) {
            let name = m.get(1).map_or("default", |name| name.as_str());
            if is_object(text) {
                functions_in(lines, number + 1, last, name, found);
            } else if has_code() {
                add(name);
            }
        } else if let Some(m) = ASSIGNED.captures(text) {
            if is_object(text) {
                functions_in(lines, number + 1, last, &m[1], found);
            } else if has_code() {
                add(m.get(2).map_or(&m[1], |name| name.as_str()));
            }
        } else if has_code() {
            add("");
        }
        number = last + 1;
    }
}

/// Does an object with fields start at the end of this line?
fn is_object(text: &str) -> bool {
    text.ends_with('{') && !text.contains('(') && !has_function(text)
}

/// `export default function () {` and `export default class extends Base {` have no name.
fn name_or_default(name: &str) -> &str {
    match name {
        "" | "extends" | "implements" => "default",
        name => name,
    }
}

/// The last line of the statement that starts in the line `first`, by the indentation. The statement ends at a closing
/// bracket that opens nothing new, or before the next statement.
fn last_line(lines: &[String], first: usize, end: usize) -> usize {
    let depth = indentation(&lines[first]);
    let mut last = first;
    for (number, line) in lines.iter().enumerate().take(end).skip(first + 1) {
        let text = line.trim();
        if text.is_empty() {
            continue;
        }
        if indentation(line) <= depth {
            if text.starts_with(['}', ')', ']', '>']) {
                if !["{", "(", "[", "=>"]
                    .iter()
                    .any(|open| text.ends_with(open))
                {
                    return number;
                }
            } else if !text.starts_with('{') {
                return last;
            }
        }
        last = number;
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_with_a_syntax_error() {
        let log = "src/a.ts:4:18: syntax error: ')' expected.\nsrc/B.svelte:5: syntax error: `<p>` was left open\n3 files";
        assert_eq!(
            TypeScript.broken_files(log),
            ["src/a.ts:4", "src/B.svelte:5"]
        );
    }

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_string).collect()
    }

    fn write(file: &Path, text: &str) {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    const CART: &str = r#"import { db } from './db';

const LIMIT = 10;
/** Saves it. */
export async function save(
  id: string,
): Promise<void> {
  await db.run(id);
}

export default function () { return 1; }

export const load = async (id: string) => {
  const rows = ids.map((i) => {
    return i;
  });
};

const short = (id: string) =>
  save(id);

export abstract class Cart extends Base {
  private items = new Map<string, Item>();

  constructor(private db: Db) {
    super();
  }

  static async add<T>(item: T) {
    if (item) {
      this.items.set(item);
    }
  }

  remove = (id: string) => {
    log(id);
  };
}

export const actions = {
  default: async ({ request }) => {
    log(request);
  },
  drop(id) {
    log(id);
  },
} satisfies Actions;
"#;

    #[test]
    fn finds_the_functions_of_a_file() {
        let expected = [
            (5, 9, "save"),
            (11, 11, "default"),
            (13, 17, "load"),
            (19, 20, "short"),
            (25, 27, "Cart.constructor"),
            (29, 33, "Cart.add"),
            (35, 37, "Cart.remove"),
            (41, 43, "actions.default"),
            (44, 46, "actions.drop"),
        ];
        let found = TypeScript.functions(&lines(CART));
        let found: Vec<(u32, u32, &str)> =
            found.iter().map(|(a, b, name)| (*a, *b, &**name)).collect();
        assert_eq!(found, expected);
    }

    #[test]
    fn finds_handlers_without_a_name_and_the_functions_of_a_commonjs_module() {
        let text = r#"app.get("/users", (req, res) => {
  res.end();
});

exports.add = function (text) {
  db.run(`
INSERT INTO notes
  VALUES (${text})
`);
};

exports.remove = (id) => db.run(id);
module.exports = function render(rows) {
  return rows;
};
module.exports = {
  list() {
    return 1;
  },
};
app.listen(3000);
"#;
        let found = TypeScript.functions(&lines(text));
        let found: Vec<(u32, u32, &str)> =
            found.iter().map(|(a, b, name)| (*a, *b, &**name)).collect();
        let expected = [
            (1, 3, ""),
            (5, 10, "add"),
            (12, 12, "remove"),
            (13, 15, "render"),
            (17, 19, "exports.list"),
        ];
        assert_eq!(found, expected);
    }

    #[test]
    fn finds_methods_with_decorators() {
        let text = r#"@Controller('users')
export class Users {
  @Get(':id') one(@Param('id') id: string) {
    return id;
  }

  @Post({
    path: '/',
  })
  @UseGuards(AuthGuard('jwt'))
  async create(
    @Body() user: User,
  ): Promise<void> {
    save(user);
  }

  get total() {
    return 1;
  }
}
"#;
        let found = TypeScript.functions(&lines(text));
        let found: Vec<(u32, u32, &str)> =
            found.iter().map(|(a, b, name)| (*a, *b, &**name)).collect();
        let expected = [
            (3, 5, "Users.one"),
            (11, 15, "Users.create"),
            (17, 19, "Users.get total"),
        ];
        assert_eq!(found, expected);
    }

    #[test]
    fn a_long_text_and_a_long_head_do_not_hide_a_condition() {
        let text = r#"export const save = async (id: string) => {
  if (
    id.length > 3 &&
    !isKnown(id)
  ) {
    const sql = `
SELECT * FROM users
  WHERE id = '${id}' -- don't
`;
    await db.run(sql);
  }
};

app.get("/", async (req, res) => {
  if (req.query.all) {
    res.end();
  }
});
"#;
        let conditions = |line| TypeScript.conditions(&lines(text), line);
        assert_eq!(conditions(10), ["if ( id.length > 3 && !isKnown(id) ) {"]);
        assert_eq!(conditions(16), ["if (req.query.all) {"]);
    }

    #[test]
    fn finds_the_functions_of_a_component() {
        let text = "<script lang=\"ts\">\n  function open(id: string) {\n    log(id);\n  }\n</script>\n\n<button onclick={() => open('a')}>a</button>\n";
        let part = |first, last, name: &str| (first, last, name.to_string());
        assert_eq!(
            TypeScript.functions(&lines(text)),
            [
                part(2, 4, "open"),
                part(1, 1, ""),
                part(5, 5, ""),
                part(7, 7, "")
            ]
        );
    }

    #[test]
    fn finds_the_conditions_around_a_line() {
        let text = r#"export class Cart {
  add(items: Item[]) {
    for (const item of items) {
      if (item.isNew &&
          item.name) {
        log(1);
      } else {
        items.forEach((i) => {
          switch (i.kind) {
            case 'a':
              log(i);
          }
        });
      }
    }
  }
}
"#;
        let conditions = |line| TypeScript.conditions(&lines(text), line);
        assert_eq!(
            conditions(11),
            [
                "for (const item of items) {",
                "} else {",
                "inside of a function value: items.forEach((i) => {",
                "switch (i.kind) {",
                "case 'a':"
            ]
        );
        assert_eq!(
            conditions(6),
            [
                "for (const item of items) {",
                "if (item.isNew && item.name) {"
            ]
        );
        assert_eq!(conditions(99), [""; 0]);
    }

    #[test]
    fn knows_own_code() {
        for (file, is_own) in [
            ("src/cart.ts", true),
            ("src/routes/+page.svelte", true),
            ("src/tests.ts", true),
            ("src/cart.test.ts", false),
            ("src/api.d.ts", false),
            ("src/api.gen.ts", false),
            ("node_modules/a/index.js", false),
            ("web/dist/index.js", false),
            ("main.go", false),
        ] {
            assert_eq!(TypeScript.is_own_code(file), is_own, "{file}");
        }
    }

    #[test]
    fn the_lock_file_tells_how_to_install() {
        for (file, text, command) in [
            ("package-lock.json", "{}", "npm ci --ignore-scripts"),
            (
                "pnpm-lock.yaml",
                "",
                "pnpm install --frozen-lockfile --ignore-scripts",
            ),
            (
                "yarn.lock",
                "# yarn lockfile v1",
                "yarn install --frozen-lockfile --ignore-scripts",
            ),
            (
                "yarn.lock",
                "__metadata:\n  version: 8",
                "yarn install --immutable --mode=skip-build",
            ),
            ("package.json", "{}", "npm install --ignore-scripts"),
        ] {
            let temp = TempFolder::new().unwrap();
            let root = temp.path();
            let project = root.join("apps/web");
            fs::create_dir_all(&project).unwrap();
            write(&root.join(file), text);
            write(&project.join("package.json"), "{}");
            assert_eq!(TypeScript.missing_packages(&project, root), None);
            let needs = r#"{"devDependencies": {"svelte": "^5.0.0"}}"#;
            write(&project.join("package.json"), needs);
            assert_eq!(TypeScript.missing_packages(&project, root), Some(command));
            fs::create_dir(root.join(PACKAGES)).unwrap();
            assert_eq!(TypeScript.missing_packages(&project, root), None);
        }
    }

    #[test]
    fn a_path_outside_of_the_repository_is_other_code() {
        let temp = TempFolder::new().unwrap();
        let top = temp.path().canonicalize().unwrap();
        let root = top.join("code");
        let project = root.join("web");
        fs::create_dir_all(root.join("shared")).unwrap();
        fs::create_dir_all(top.join("other")).unwrap();
        for (file, text, is_other) in [
            (
                "package.json",
                r#"{"dependencies": {"a": "^1.0.0", "b": "file:../shared"}}"#,
                false,
            ),
            (
                "package.json",
                r#"{"dependencies": {"b": "link:../../other"}}"#,
                true,
            ),
            (
                "tsconfig.json",
                "{ // texts\n \"extends\": \"../tsconfig.json\", \"outDir\": \"./dist\", \"paths\": {\"$s/*\": [\"../shared/*\"]}}",
                false,
            ),
            (
                "tsconfig.json",
                r#"{"compilerOptions": {"paths": {"$s/*": ["../../other/*"]}}}"#,
                true,
            ),
        ] {
            let _ = fs::remove_dir_all(&project);
            write(&project.join(file), text);
            assert_eq!(uses_other_code(&project, &root), is_other, "{text}");
        }
        // `npm link`
        let _ = fs::remove_dir_all(&project);
        fs::create_dir_all(project.join("node_modules/@acme")).unwrap();
        symlink(root.join("shared"), project.join("node_modules/@acme/a")).unwrap();
        assert!(!uses_other_code(&project, &root));
        symlink(top.join("other"), project.join("node_modules/@acme/b")).unwrap();
        assert!(uses_other_code(&project, &root));
        // a repository inside of the project
        let _ = fs::remove_dir_all(&project);
        fs::create_dir_all(project.join("node_modules/a/.git")).unwrap();
        assert!(!uses_other_code(&project, &root));
        fs::create_dir_all(project.join("src/lib/.git")).unwrap();
        assert!(uses_other_code(&project, &root));
    }

    #[test]
    fn the_files_of_a_commit_get_the_installed_packages() {
        let temp = TempFolder::new().unwrap();
        let top = temp.path().canonicalize().unwrap();
        let (root, copy) = (top.join("code"), top.join("copy"));
        write(&root.join("node_modules/lodash/index.d.ts"), "lodash");
        write(&root.join("node_modules/.package-lock.json"), "state");
        write(&root.join("packages/lib/index.ts"), "now");
        write(&root.join("packages/lib/node_modules/b/index.d.ts"), "b");
        fs::create_dir_all(root.join("node_modules/@acme")).unwrap();
        symlink("../../packages/lib", root.join("node_modules/@acme/lib")).unwrap();
        write(&copy.join("packages/lib/index.ts"), "of the commit");
        write(&copy.join("web/package.json"), "{}");
        TypeScript.complete(&root, &copy, "web/").unwrap();
        let read = |file: &str| fs::read_to_string(copy.join(file)).unwrap();
        assert_eq!(read("node_modules/lodash/index.d.ts"), "lodash");
        assert_eq!(read("node_modules/@acme/lib/index.ts"), "of the commit");
        assert_eq!(read("packages/lib/node_modules/b/index.d.ts"), "b");
        assert!(!uses_other_code(&copy.join("web"), &copy));
        assert_eq!(
            installed(&copy.join("web"), &copy),
            installed(&root.join("web"), &root)
        );
    }
}
