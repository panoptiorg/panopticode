//! A run of the engine for another program: load the facts and the rules,
//! prepare the program for the settings, and solve it.
//!
//! ```no_run
//! # fn main() -> Result<(), String> {
//! use flow::{engine, settings::Settings};
//! let settings = Settings::product();
//! let (mut prog, mut cat) = engine::load(&["facts".into()], &["rules.toml".into()], &settings)?;
//! let solved = engine::solve(&mut prog, &mut cat, &settings, |_, _| Ok(()))?;
//! println!("{} findings", solved.solver.findings().len());
//! # Ok(())
//! # }
//! ```
//!
//! A few settings and counters belong to the process. So only one run can
//! work in a process at a time.

use std::path::PathBuf;
use std::time::Instant;

use crate::algebra::MinSets;
use crate::catalog::Catalog;
use crate::implementers::Census;
use crate::ir::Program;
use crate::settings::{Settings, Sources};
use crate::solve::{RenderCensus, RowOnlyCensus, Solver};

/// The types that an interface call without a target may get, and the calls
/// times types up to which a method with more types gets them too.
const IMPLEMENTERS_PER_CALL: usize = 64;
const IMPLEMENTERS_IN_ALL: usize = 256;

/// What the steps before the solver did with the program.
#[derive(Default)]
pub struct Prepared {
    pub implementers: Option<Census>,
    pub printed_by_type_only: Option<u64>,
    pub hidden_by_print_method: Option<u64>,
    /// The sets of functions with the same code, and the copies in them.
    pub joined: Option<(usize, usize)>,
    pub uncalled: usize,
    /// The calls that a `[[like]]` row models.
    pub like: u64,
    pub row_only: RowOnlyCensus,
    pub render: RenderCensus,
    pub duplicate_functions: u64,
}

/// A program with the summary of each function.
pub struct Solved<'p> {
    pub solver: Solver<'p, MinSets>,
    pub times: SolvedTimes,
}

/// The time of each part of `solve`, in nanoseconds.
#[derive(Clone, Copy, Debug, Default)]
pub struct SolvedTimes {
    pub prepare_ns: u64,
    pub setup_ns: u64,
    pub solve_ns: u64,
}

/// Loads the folders with facts into one program, and the rule files for it.
/// Each folder is one repository (see `load::repo_id_of`).
pub fn load(
    flow_ir: &[PathBuf],
    rules: &[PathBuf],
    settings: &Settings,
) -> Result<(Program, Catalog), String> {
    set_process_modes(settings);
    let mut prog = load_program(flow_ir)?;
    let cat = load_rules(rules, &mut prog)?;
    Ok((prog, cat))
}

pub fn load_program(flow_ir: &[PathBuf]) -> Result<Program, String> {
    let dirs: Vec<(String, PathBuf)> = flow_ir
        .iter()
        .map(|d| crate::load::repo_id_of(d).map(|id| (id, d.clone())))
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    crate::load::load_repos(&dirs).map_err(|e| e.to_string())
}

pub fn load_rules(files: &[PathBuf], prog: &mut Program) -> Result<Catalog, String> {
    let read =
        |f: &PathBuf| std::fs::read_to_string(f).map_err(|e| format!("{}: {e}", f.display()));
    let texts: Vec<String> = files.iter().map(read).collect::<Result<_, _>>()?;
    let refs: Vec<&str> = texts.iter().map(|t| t.as_str()).collect();
    Catalog::parse_many(&refs, prog).map_err(|e| match file_of_error(&e) {
        Some((n, rest)) if n <= files.len() => format!("{}{rest}", files[n - 1].display()),
        _ => format!("rules: {e}"),
    })
}

/// The catalog parser knows its files by number only: "catalog file 3: text" gives (3, ": text").
fn file_of_error(e: &str) -> Option<(usize, &str)> {
    let rest = e.strip_prefix("catalog file ")?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    Some((
        rest[..digits].parse().ok().filter(|n| *n > 0)?,
        &rest[digits..],
    ))
}

/// The settings that the parts of the engine read from the process or from
/// the thread. They come before the first path is made.
pub fn set_process_modes(settings: &Settings) {
    crate::ports::set(settings.by_field);
    crate::ports::set_outside(settings.outside_callers);
    crate::algebra::set_long_paths(settings.long_paths);
}

/// Prepares the program for the settings and solves it. `before` runs
/// between the two: it can report what the preparation did, and it can set
/// the progress lines or the trace of the solver.
///
/// The caller takes the findings with `solved.solver.findings()`. When
/// `solver.memory_stop` is set, the run stopped at its memory limit and has
/// no complete result.
pub fn solve<'p>(
    prog: &'p mut Program,
    cat: &'p mut Catalog,
    settings: &Settings,
    before: impl FnOnce(&Prepared, &mut Solver<'p, MinSets>) -> Result<(), String>,
) -> Result<Solved<'p>, String> {
    settings.check()?;
    set_process_modes(settings);
    crate::algebra::set_loops(prog.fields.iter().map(|f| f.loops));
    let mut times = SolvedTimes::default();
    let t = Instant::now();
    let prepared = prepare(prog, cat, settings)?;
    times.prepare_ns = t.elapsed().as_nanos() as u64;
    let t = Instant::now();
    let mut solver: Solver<'p, MinSets> = Solver::new(prog, cat);
    solver.limits = settings.limits.clone();
    solver.threads = settings.threads;
    solver.coarse_steps = settings.coarse_steps;
    before(&prepared, &mut solver)?;
    times.setup_ns = t.elapsed().as_nanos() as u64;
    let t = Instant::now();
    solver.solve_all();
    times.solve_ns = t.elapsed().as_nanos() as u64;
    Ok(Solved { solver, times })
}

/// The steps that change the program before the solver reads it. Their order
/// matters: a later step reads what the steps before it added.
fn prepare(prog: &mut Program, cat: &mut Catalog, settings: &Settings) -> Result<Prepared, String> {
    let mut done = Prepared {
        duplicate_functions: prog.duplicate_functions as u64,
        ..Default::default()
    };
    if let Some(list) = &settings.classes {
        cat.keep_classes(list)?;
    }
    if settings.sources == Sources::Requests {
        cat.keep_requests();
    }
    crate::used_interface::name_calls(prog, cat);
    if settings.implementers {
        let census = crate::implementers::add_implementers(
            prog,
            cat,
            IMPLEMENTERS_PER_CALL,
            IMPLEMENTERS_IN_ALL,
        );
        done.implementers = Some(census);
    }
    prog.checked_places = settings.limits.checked_places;
    if settings.limits.exact_callbacks {
        prog.folded_variables = crate::variables::fold_single_writes(prog);
    }
    if settings.limits.function_places {
        // before the copies are joined: a start keeps its own list
        crate::start_lists::add(prog);
    }
    if settings.format_verbs {
        done.printed_by_type_only = Some(crate::format_verbs::drop_type_only(prog));
    }
    if !cat.prints.is_empty() {
        done.hidden_by_print_method = Some(crate::prints::drop_hidden(prog, cat));
    }
    done.like = crate::like::mark_calls(prog, cat);
    done.row_only = crate::solve::add_row_only_candidates(prog, cat);
    done.render = crate::solve::add_render_sites(prog, cat);
    if settings.join_copies {
        prog.joined = crate::one_body::join_copies(prog, &cat.named_types());
        done.joined = Some((prog.joined.sets, prog.joined.copies));
    }
    if settings.own_captures {
        crate::captures::number(prog);
    }
    // the last step: the checker reads the program with these records
    done.uncalled = crate::uncalled::drop_uncalled(prog);
    Ok(done)
}

impl Prepared {
    /// The report as lines of text.
    pub fn lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(c) = &self.implementers {
            out.push(format!(
                "interface calls without a target: {} sites of {} methods; one type {}, several {}, library {}, none {}, too many {}",
                c.sites, c.methods, c.one, c.several, c.library, c.none, c.over
            ));
            out.extend(c.lines.iter().map(|l| format!("  {l}")));
        }
        if let Some(n) = self.printed_by_type_only {
            out.push(format!("operands printed by their type only: {n}"));
        }
        if let Some(n) = self.hidden_by_print_method {
            out.push(format!("operands that their own print method hides: {n}"));
        }
        if let Some((sets, copies)) = self.joined {
            out.push(format!(
                "copies of a function with the same code: {copies} in {sets} sets"
            ));
        }
        if self.uncalled > 0 {
            out.push(format!(
                "records for all callers that no call needs: {}",
                self.uncalled
            ));
        }
        if self.like > 0 {
            out.push(format!(
                "calls of unknown functions that are like a known one: {}",
                self.like
            ));
        }
        let r = &self.render;
        if r.rows_with_via > 0 {
            out.push(format!(
                "sink arguments rendered by a method of their type: {} calls added; read whole: {} (type not known), {} (no such method with a body)",
                r.added, r.type_not_known, r.no_method_body
            ));
        }
        let o = &self.row_only;
        out.push(format!(
            "closed interface sites with a catalog row on the static callee: {} (sink {}, source {}, summary {}; empty targets {})",
            o.sites, o.sink, o.source, o.summary, o.empty_targets
        ));
        if self.duplicate_functions > 0 {
            out.push(format!(
                "flow: {} function(s) occur twice with equal content; each is kept once",
                self.duplicate_functions
            ));
        }
        out
    }
}
