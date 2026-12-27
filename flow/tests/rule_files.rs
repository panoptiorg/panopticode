//! The public rule files in `rules/`, one set for each language: they load,
//! no row is there twice, and each Go name belongs to the standard library or
//! to a listed public module.

use flow::catalog::{Catalog, RuleKind};
use flow::ir::Program;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use toml::Value;

fn rules_folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../rules")
}

/// The files that the program always uses, or the ones that a user switches on.
fn rule_files(folder: &Path) -> Vec<(String, String)> {
    let mut files: Vec<(String, String)> = std::fs::read_dir(folder)
        .unwrap_or_else(|e| panic!("{}: {e}", folder.display()))
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|x| x == "toml"))
        .map(|path| {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, std::fs::read_to_string(&path).unwrap())
        })
        .collect();
    files.sort();
    files
}

/// The folders of the languages. A program has the rules of one of them.
const LANGUAGES: [&str; 2] = ["go", "typescript"];

/// The files of a language, also those that a user switches on. A name has its
/// folder: `go/starts.toml`.
fn all_files(language: &str) -> Vec<(String, String)> {
    let mut files = Vec::new();
    for folder in [language.to_string(), format!("{language}/optional")] {
        let path = rules_folder().join(&folder);
        if path.is_dir() {
            let found = rule_files(&path).into_iter();
            files.extend(found.map(|(name, text)| (format!("{folder}/{name}"), text)));
        }
    }
    assert!(!files.is_empty(), "there are no rule files for {language}");
    files
}

/// Each row of a file: its kind and its keys.
fn rows(text: &str) -> Vec<(String, toml::Table)> {
    let file: toml::Table = toml::from_str(text).unwrap();
    let mut out = Vec::new();
    for (kind, value) in file {
        if let Value::Array(list) = value {
            let tables = list.into_iter().filter_map(|row| match row {
                Value::Table(t) => Some((kind.clone(), t)),
                _ => None,
            });
            out.extend(tables);
        }
    }
    out
}

fn text_of<'a>(row: &'a toml::Table, key: &str) -> Option<&'a str> {
    row.get(key).and_then(Value::as_str)
}

fn public_modules() -> BTreeSet<String> {
    let text = std::fs::read_to_string(rules_folder().join("go/modules.txt")).unwrap();
    text.lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect()
}

/// The names with a host in their first part: `github.com/google/uuid.Parse`.
/// A name of the standard library has no dot before its first slash.
fn names_with_host(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || "._-/".contains(c)))
        .filter(|name| {
            name.split_once('/').is_some_and(|(host, rest)| {
                host.trim_matches('.').contains('.') && !rest.is_empty()
            })
        })
}

fn is_listed(name: &str, modules: &BTreeSet<String>) -> bool {
    modules.iter().any(|m| {
        name.strip_prefix(m.as_str())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '.']))
    })
}

#[test]
fn each_file_loads_alone_and_all_load_together() {
    for language in LANGUAGES {
        let files = all_files(language);
        for (name, text) in &files {
            Catalog::parse(text, &mut Program::new()).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        let texts: Vec<&str> = files.iter().map(|(_, text)| text.as_str()).collect();
        let all = Catalog::parse_many(&texts, &mut Program::new()).unwrap();
        assert!(!all.sinks.is_empty(), "{language} has no ends");
        if language == "go" {
            assert!(!all.sources.is_empty() && !all.summaries.is_empty());
        }
        // one layer: a file of a user with `layer = 1` replaces each row here
        assert!(
            all.replaced.is_empty(),
            "rows that never count: {:?}",
            all.replaced
        );
    }
}

#[test]
fn no_row_is_there_twice() {
    for language in LANGUAGES {
        let mut seen: BTreeMap<String, String> = BTreeMap::new();
        for (name, text) in all_files(language) {
            for (kind, row) in rows(&text) {
                // the star of a receiver does not make another function
                let key = format!("{kind} {row}").replace("(*", "(");
                if let Some(other) = seen.insert(key.clone(), name.clone()) {
                    panic!("the same row is in {other} and in {name}:\n{key}");
                }
            }
        }
    }
}

#[test]
fn each_name_can_match_a_function() {
    for (file, text) in LANGUAGES.into_iter().flat_map(all_files) {
        for (kind, row) in rows(&text) {
            for key in [
                "callee",
                "value",
                "endpoint",
                "field_ctor",
                "name",
                "class",
                "type",
                "decorator",
                "under",
            ] {
                // the value of a message is a place, and not the name of a function
                if kind == "client" && key == "value" {
                    continue;
                }
                let Some(name) = text_of(&row, key) else {
                    continue;
                };
                let bad = name.is_empty() || name.contains(['{', '}', ' ', '|', '\\']);
                assert!(!bad, "{file}: [[{kind}]] {key} = {name:?} matches nothing");
                let star = name
                    .find('*')
                    .filter(|&at| at + 1 < name.len() && !name.starts_with("(*"));
                assert!(
                    star.is_none(),
                    "{file}: {name:?}: a star is only for the end of a name"
                );
            }
            let says_where = [
                "callee",
                "value",
                "endpoint",
                "field",
                "class",
                "name",
                "type",
                "decorator",
            ];
            assert!(
                says_where.iter().any(|key| row.contains_key(*key)),
                "{file}: [[{kind}]] names nothing: {row}"
            );
        }
    }
}

/// Rows and comments: a module that is not in the list can be a private one.
#[test]
fn each_name_belongs_to_a_public_module() {
    let modules = public_modules();
    let source_of_models = "github.com/github/codeql";
    for (file, text) in all_files("go") {
        for name in names_with_host(&text) {
            assert!(
                name == source_of_models
                    || name.starts_with(&format!("{source_of_models}."))
                    || is_listed(name, &modules),
                "{file}: {name} is in no module of rules/go/modules.txt"
            );
        }
    }
}

#[test]
fn each_listed_module_has_a_row() {
    let text: String = all_files("go").into_iter().map(|(_, text)| text).collect();
    let used: Vec<&str> = names_with_host(&text).collect();
    for module in public_modules() {
        let one = BTreeSet::from([module.clone()]);
        assert!(
            used.iter().any(|name| is_listed(name, &one)),
            "no row names {module}"
        );
    }
}

/// The names are as a call has them: with the major version, and with the
/// interface that the code uses or the one that declares the method.
#[test]
fn well_known_functions_have_a_rule() {
    let mut prog = Program::new();
    let files = rule_files(&rules_folder().join("go"));
    let texts: Vec<&str> = files.iter().map(|(_, text)| text.as_str()).collect();
    let rules = Catalog::parse_many(&texts, &mut prog).unwrap();
    for (function, class) in [
        ("(*database/sql.DB).Prepare", "sql"),
        ("(*database/sql.Tx).QueryContext", "sql"),
        ("(*gorm.io/gorm.DB).Raw", "sql"),
        ("(*github.com/jmoiron/sqlx.DB).Queryx", "sql"),
        ("(github.com/jackc/pgx/v5.Tx).Exec", "sql"),
        ("(*github.com/jackc/pgx/v4/pgxpool.Pool).Query", "sql"),
        ("(*github.com/uptrace/bun.SelectQuery).Where", "sql"),
        ("(github.com/beego/beego/v2/client/orm.DML).Raw", "sql"),
        (
            "(github.com/Masterminds/squirrel.SelectBuilder).Query",
            "sql",
        ),
        ("(*github.com/doug-martin/goqu/v9.Database).Exec", "sql"),
        ("(github.com/uptrace/bun.Tx).ExecContext", "sql"),
        ("gorm.io/gorm.Expr", "sql"),
        ("(gorm.io/gorm.ChainInterface).Where", "sql"),
        ("(*github.com/jackc/pgx/v5/pgconn.PgConn).Exec", "sql"),
        ("os/exec.CommandContext", "exec"),
        ("(*golang.org/x/crypto/ssh.Session).Run", "exec"),
        ("os.Open", "file"),
        ("net/http.ServeFile", "file"),
        ("(github.com/labstack/echo/v4.Context).File", "file"),
        ("(github.com/spf13/afero.Fs).Open", "file"),
        ("(*github.com/minio/minio-go/v7.Client).GetObject", "file"),
        (
            "(*github.com/aws/aws-sdk-go-v2/service/s3.Client).GetObject",
            "file",
        ),
        ("(*os.File).Write", "file_data"),
        ("fmt.Println", "log"),
        ("log/slog.InfoContext", "log"),
        ("github.com/golang/glog.Infof", "log"),
        ("k8s.io/klog/v2.Infof", "log"),
        ("(github.com/labstack/echo/v4.Logger).Infof", "log"),
        ("net/http.Get", "http"),
        ("(*github.com/go-resty/resty/v2.Request).Post", "http"),
        (
            "(*github.com/go-resty/resty/v2.Request).SetBody",
            "http_data",
        ),
    ] {
        let found = rules.rule_named(RuleKind::Sink, function);
        let of_class = |i: &u32| rules.sinks[*i as usize].class == class;
        assert!(found.iter().any(of_class), "no end `{class}` at {function}");
    }
    for function in [
        "(*github.com/gofiber/fiber/v2.Ctx).Query",
        "(github.com/gofiber/fiber/v3.Req).Params",
        "(*github.com/valyala/fasthttp.RequestCtx).PostBody",
        "(*github.com/beego/beego/v2/server/web.Controller).GetString",
        "(*github.com/emicklei/go-restful/v3.Request).PathParameter",
        "(*github.com/gorilla/websocket.Conn).ReadMessage",
        "(github.com/julienschmidt/httprouter.Params).ByName",
        "(*github.com/segmentio/kafka-go.Reader).ReadMessage",
    ] {
        let found = rules.rule_named(RuleKind::Source, function);
        assert!(!found.is_empty(), "no start at {function}");
    }
    for function in [
        "os.ReadFile",
        "net/url.Parse",
        "net/http.Get",
        "(*net/http.Client).Do",
        "net.SplitHostPort",
        "(*os/exec.Cmd).Run",
        "(github.com/twmb/franz-go/pkg/kgo.Fetches).EachPartition",
        "(*github.com/twmb/franz-go/pkg/kgo.FetchesRecordIter).Next",
        "google.golang.org/protobuf/proto.CloneOf",
        "(*google.golang.org/protobuf/types/known/structpb.Struct).AsMap",
        // without a row, a text gives no route through an error
        "errors.New",
        "fmt.Errorf",
        "github.com/pkg/errors.New",
        "github.com/pkg/errors.Wrapf",
        "golang.org/x/xerrors.Errorf",
        "github.com/cockroachdb/errors.Newf",
        "github.com/juju/errors.Annotatef",
        "(*github.com/joomcode/errorx.Type).New",
    ] {
        let found = rules.rule_named(RuleKind::Summary, function);
        assert!(!found.is_empty(), "no way through {function}");
    }
    for function in [
        "(*database/sql.DB).QueryRow",
        "(*github.com/jackc/pgx/v5/pgxpool.Tx).Query",
        "(*github.com/jmoiron/sqlx.DB).Queryx",
        "(github.com/redis/go-redis/v9.Cmdable).Set",
        "(github.com/IBM/sarama.SyncProducer).SendMessage",
    ] {
        let found = rules.rule_named(RuleKind::Neutral, function);
        assert!(
            !found.is_empty(),
            "the answer of {function} holds the question"
        );
    }
    for function in [
        "fmt.Println",
        "fmt.Errorf",
        "github.com/pkg/errors.Wrapf",
        "log/slog.Info",
        "(*log/slog.Logger).Info",
    ] {
        let found = rules.rule_named(RuleKind::Prints, function);
        assert!(!found.is_empty(), "no print method at {function}");
    }
}

#[test]
fn well_known_functions_of_typescript_have_a_rule() {
    let files = rule_files(&rules_folder().join("typescript"));
    let texts: Vec<&str> = files.iter().map(|(_, text)| text.as_str()).collect();
    let rules = Catalog::parse_many(&texts, &mut Program::new()).unwrap();
    for (function, class) in [("console.log", "log"), ("fetch", "http")] {
        let found = rules.rule_named(RuleKind::Sink, function);
        let of_class = |i: &u32| rules.sinks[*i as usize].class == class;
        assert!(found.iter().any(of_class), "no end `{class}` at {function}");
    }
}

/// The class of a sink decides which values are harmless: a class without an
/// entry in classes.toml has no such list.
#[test]
fn each_class_is_declared() {
    for language in LANGUAGES {
        classes_are_declared(&all_files(language));
    }
}

fn classes_are_declared(files: &[(String, String)]) {
    let classes: BTreeSet<String> = files
        .iter()
        .flat_map(|(_, text)| rows(text))
        .filter(|(kind, _)| kind == "class")
        .filter_map(|(_, row)| text_of(&row, "name").map(str::to_string))
        .collect();
    for (file, text) in files {
        for (kind, row) in rows(text) {
            if kind == "sink" {
                let class = text_of(&row, "class").unwrap();
                assert!(
                    classes.contains(class),
                    "{file}: the class {class} is not declared"
                );
            }
        }
    }
}

/// The table in the README has each file, with the number of its rows.
#[test]
fn the_readme_has_the_number_of_rows() {
    let readme = std::fs::read_to_string(rules_folder().join("README.md")).unwrap();
    let counts: BTreeMap<&str, String> = readme
        .lines()
        .filter_map(|line| {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            let [_, file, _, count, _] = cells[..] else {
                return None;
            };
            Some((file.trim_matches('`'), count.replace(',', "")))
        })
        .collect();
    for (name, text) in LANGUAGES.into_iter().flat_map(all_files) {
        let rows = rows(&text).len().to_string();
        assert_eq!(
            counts.get(name.as_str()),
            Some(&rows),
            "{name} in the table of rules/README.md"
        );
    }
}

/// The example in the README is a rule file that loads.
#[test]
fn the_example_of_the_readme_loads() {
    let readme = std::fs::read_to_string(rules_folder().join("README.md")).unwrap();
    let (_, rest) = readme
        .split_once("```toml\n")
        .expect("the README has an example");
    let (example, _) = rest.split_once("```").unwrap();
    let catalog = Catalog::parse(example, &mut Program::new()).unwrap();
    assert_eq!(
        (
            catalog.sinks.len(),
            catalog.summaries.len(),
            catalog.neutrals.len()
        ),
        (2, 2, 1)
    );
}
