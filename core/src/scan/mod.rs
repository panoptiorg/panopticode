//! The commands for the code of services: `scan`, `links`, `ask` and `diff`.
//!
//! `scan` turns the code of a service into routes. A frontend, one for each language, writes facts (Flow IR), and the
//! engine in `flow/` follows the data through them with the rules of `rules/`. `language` has all that depends on the
//! language of the code. `links` joins scanned services at the
//! calls between them. `ask` only reads results. `diff` compares two versions of one service.
//!
//! All commands use one results folder with a sub-folder for each service (see `results`).

pub mod address;
pub mod ask;
pub mod contract;
pub mod diff;
pub mod joins;
pub mod language;
pub mod links;
pub mod message;
pub mod methods;
pub mod names;
pub mod print;
pub mod results;
pub mod rules;
pub mod service;
pub mod services;
pub mod starts;
pub mod tool;
pub mod version;
pub mod wires;
pub mod world;

use crate::output::Format;
use language::Language;
use std::path::PathBuf;

/// Exit code: wrong arguments, also a class or a kind of place that does not exist.
pub const WRONG_ARGUMENTS: i32 = 2;
/// Exit code: `--fail-on` matched.
pub const FAILED_ON: i32 = 3;
/// Exit code: there is no result, because a limit was reached or the frontend failed.
pub const NO_RESULT: i32 = 4;

/// The folder of the links between the services, in the results folder.
pub const LINKS: &str = ".links";
/// The folder for the results of single versions, in the results folder.
pub const VERSIONS: &str = ".at";

/// Where the results are.
#[derive(clap::Args, Clone, Debug)]
pub struct Results {
    /// Folder with the results, one sub-folder for each service
    #[arg(
        long,
        value_name = "DIR",
        default_value = "panopti-results",
        env = "PANOPTI_RESULTS",
        global = true
    )]
    pub results: PathBuf,
}

/// How a service is scanned. `scan` and `diff` share these options.
#[derive(clap::Args, Clone, Debug)]
pub struct ScanOptions {
    /// Language of the services. Default: Go for a folder with a go.mod file, else TypeScript
    #[arg(long, value_enum)]
    pub language: Option<Language>,
    /// The frontend for Go
    #[arg(
        long,
        value_name = "PROGRAM",
        default_value = "pc-fe",
        env = "PANOPTI_GO_FRONTEND"
    )]
    pub go_frontend: PathBuf,
    /// The frontend for TypeScript, JavaScript, Svelte and JSX
    #[arg(
        long,
        value_name = "PROGRAM",
        default_value = "pc-fe-ts",
        env = "PANOPTI_TS_FRONTEND"
    )]
    pub ts_frontend: PathBuf,
    /// Own rules: a file, or a folder with *.toml files. Can be given more than once
    #[arg(long = "rules", value_name = "PATH")]
    pub rules: Vec<PathBuf>,
    /// Own libraries that stay a black box (regular expression on the import path, or on the name of the package)
    #[arg(long, value_name = "REGEX")]
    pub leave_out: Option<String>,
    /// First level to try: 1 all values, 2 only data of requests, 3 also without the calls to services that are not scanned, 4 also with small limits
    #[arg(long, value_name = "1-4", default_value_t = 1, value_parser = clap::value_parser!(u8).range(1..=4))]
    pub level: u8,
    /// Threads of the engine. The result is the same; more threads need more memory
    #[arg(long, value_name = "N", default_value_t = 1)]
    pub threads: usize,
    /// Memory limit of the engine in MB. When a level needs more, the next level runs. The frontend tries to stay below
    /// it, and can go over it
    #[arg(long, value_name = "MB", default_value_t = 14000)]
    pub memory_mb: u64,
    /// Time limit in minutes for each level, and also for the frontend
    #[arg(long, value_name = "N", default_value_t = 30.0)]
    pub minutes: f64,
    /// Keep the facts and the rule files of the scan in the results folder
    #[arg(long)]
    pub keep: bool,
    /// Scan again, also when nothing changed
    #[arg(long)]
    pub force: bool,
}

/// What a command prints.
#[derive(clap::Args, Clone, Debug)]
pub struct Printed {
    /// Format of the output
    #[arg(long, value_enum, default_value_t = Format::Text)]
    pub format: Format,
    /// Also show the routes that have a guess
    #[arg(long)]
    pub guesses: bool,
    /// Exit with code 3 when a shown route (for `diff`: a new one) ends at one of these classes (comma-separated), or at any class
    #[arg(long, value_name = "CLASS,...|any")]
    pub fail_on: Option<String>,
}

/// Find the routes of one or more services: where does the data of a request go?
///
/// A service is a Go module, or a project in TypeScript or JavaScript, also with Svelte and JSX.
///
/// The services are joined with each other, and with the results that exist, at the gRPC calls between them. They are
/// scanned again until the joined result does not change. A service that did not change since the last scan is not
/// scanned again.
#[derive(clap::Args, Clone, Debug)]
pub struct ScanArgs {
    /// Folders of services: with a go.mod file, or with a package.json or tsconfig.json file
    #[arg(value_name = "FOLDER", default_value = ".")]
    pub folders: Vec<PathBuf>,
    /// Name of the service (only with one folder). Default: the name of the folder
    #[arg(long)]
    pub name: Option<String>,
    /// Services that are scanned at the same time
    #[arg(long, value_name = "N", default_value_t = 1)]
    pub jobs: usize,
    /// Join each scanned service only with the results that are there, and do not join the other services again. For
    /// many commands with one results folder: run `links` after all of them
    #[arg(long)]
    pub join_later: bool,
    #[command(flatten)]
    pub at: Results,
    #[command(flatten)]
    pub how: ScanOptions,
    #[command(flatten)]
    pub print: Printed,
}

/// Join results at the gRPC calls between the services, for example results from other machines. `scan` does it by itself
#[derive(clap::Args, Clone, Debug)]
pub struct LinksArgs {
    #[command(flatten)]
    pub at: Results,
    /// `scan` starts `links` with these three options: make only the links of this service, as if it had the methods
    /// in the file --methods, and write them into the folder --into
    #[arg(long, hide = true, requires_all = ["methods", "into"])]
    pub service: Option<String>,
    #[arg(long, hide = true, requires = "service")]
    pub methods: Option<PathBuf>,
    #[arg(long, hide = true, requires = "service")]
    pub into: Option<PathBuf>,
}

/// Ask about the results: where does data go, what reaches a line, and why? No engine runs
#[derive(clap::Args, Clone, Debug)]
pub struct AskArgs {
    #[command(subcommand)]
    pub question: ask::Question,
    #[command(flatten)]
    pub at: Results,
    /// Print the answer as JSON
    #[arg(long, global = true)]
    pub json: bool,
    /// Also show the routes that have a guess
    #[arg(long, global = true)]
    pub guesses: bool,
    /// Show each step of a route
    #[arg(long, global = true)]
    pub steps: bool,
    /// Show the code of the steps. Needs --repo
    #[arg(long, global = true)]
    pub code: bool,
    /// Git repository of the service, for --code and for the question `change`
    #[arg(long, global = true, value_name = "FOLDER")]
    pub repo: Option<PathBuf>,
    /// Only routes that end at one of these (comma-separated): log, sql, exec, html, file, http, redirect, queue,
    /// cache, search, database, call, or a class of your own rules. For the questions `starts`, `api`, `place`, `why`,
    /// `change` and `from`
    #[arg(long, global = true, value_name = "KIND,...")]
    pub kinds: Option<String>,
    /// Show at most this number of routes in the text. With --json, all routes are in the answer
    #[arg(long, global = true, value_name = "N", default_value_t = 20)]
    pub max: usize,
}

/// Show what a change does to the data flows of a service: which flows are new, gone or moved.
///
/// Give the folder of the service and a change (`main..HEAD`, or only `main` to compare with the files as they are
/// now): both versions are scanned. The version before the change is the last common commit of both sides. Your
/// repository does not change. Or give two results of the same service, or two folders with the results of many
/// services.
///
/// Exit code: 0 also when there are new flows, 3 when a new flow matches --fail-on, 4 when one side has no result.
#[derive(clap::Args, Clone, Debug)]
pub struct DiffArgs {
    /// Folder of the service (with go.mod, package.json or tsconfig.json, in a git repository), or the result before the change
    #[arg(value_name = "FOLDER|RESULT")]
    pub before: PathBuf,
    /// The change `<base>..<head>` or `<base>`, or the result after the change
    #[arg(value_name = "CHANGE|RESULT")]
    pub after: String,
    /// Name of the service in the results folder (only with a change). Default: the name of the folder
    #[arg(long)]
    pub name: Option<String>,
    /// Show each step of a flow, not only the changed ones
    #[arg(long)]
    pub steps: bool,
    /// Show at most this number of flows of each kind
    #[arg(long, value_name = "N", default_value_t = 20)]
    pub max: usize,
    #[command(flatten)]
    pub at: Results,
    #[command(flatten)]
    pub how: ScanOptions,
    #[command(flatten)]
    pub print: Printed,
}
