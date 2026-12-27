//! The statistics of a run: what `flow run --stats` writes, and the lines about
//! the same numbers on stderr. Nothing here changes a finding.

use crate::algebra::*;
use crate::catalog::{Catalog, RuleKind};
use crate::cli::finding_json;
use crate::ir::{Callee, Program};
use crate::mem::peak_rss_bytes;
use crate::proto::Dispatch;
use crate::solve::{Finding, FnTime, Hop, HopKind, RowLimitCutOnFinding, Solver};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::Instant;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Quantiles {
    pub median: f64,
    #[serde(default)]
    pub p90: f64,
    pub p99: f64,
    pub max: f64,
}

/// The distribution of one measure over the functions of a run.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Dist {
    pub median: f64,
    pub p90: f64,
    pub p99: f64,
    pub max: f64,
}

fn dist(mut v: Vec<f64>) -> Dist {
    if v.is_empty() {
        return Dist {
            median: 0.0,
            p90: 0.0,
            p99: 0.0,
            max: 0.0,
        };
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let at = |q: f64| v[(((v.len() as f64) * q).ceil() as usize).clamp(1, v.len()) - 1];
    Dist {
        median: at(0.5),
        p90: at(0.9),
        p99: at(0.99),
        max: *v.last().unwrap(),
    }
}

/// One of the functions with the largest solve wall time.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct TopFn {
    pub function: String,
    pub solve_seconds: f64,
    #[serde(default)]
    pub setup_seconds: f64,
    #[serde(default)]
    pub work_seconds: f64,
    #[serde(default)]
    pub export_seconds: f64,
    /// The named sub-parts of the setup (state, nodes, steps, sites; the
    /// sites part carries the catalog match and the callee rows as
    /// sub-parts).
    #[serde(default)]
    pub setup_state_seconds: f64,
    #[serde(default)]
    pub setup_nodes_seconds: f64,
    #[serde(default)]
    pub setup_steps_seconds: f64,
    #[serde(default)]
    pub setup_sites_seconds: f64,
    #[serde(default)]
    pub setup_catalog_seconds: f64,
    #[serde(default)]
    pub setup_callee_rows_seconds: f64,
    /// Catalog rows whose pattern was tested (and matched) in this function.
    #[serde(default)]
    pub catalog_rows_tested: u64,
    #[serde(default)]
    pub catalog_rows_matched: u64,
    /// Catalog rows that matched only after the generic-name normalization.
    #[serde(default)]
    pub generic_matches: u64,
    pub nodes: u64,
    pub steps: u64,
    pub sites: u64,
    pub constraints: u64,
    pub local_facts: u64,
    pub applies: u64,
    pub rows: u64,
    pub frame_members: u64,
    pub heap_pushes: u64,
    pub rounds: u64,
    pub path_cuts: u64,
    pub node_limit: u64,
    pub row_limit: u64,
}

/// One of the functions with the largest solve wall time per local fact
/// (functions with 20 local facts or more).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct TopFnPerFact {
    pub function: String,
    pub solve_seconds: f64,
    pub setup_seconds: f64,
    pub work_seconds: f64,
    pub export_seconds: f64,
    /// The named sub-parts of the setup, as in `TopFn`.
    pub setup_state_seconds: f64,
    pub setup_nodes_seconds: f64,
    pub setup_steps_seconds: f64,
    pub setup_sites_seconds: f64,
    pub setup_catalog_seconds: f64,
    pub setup_callee_rows_seconds: f64,
    /// Catalog rows whose pattern was tested (and matched) in this function.
    pub catalog_rows_tested: u64,
    pub catalog_rows_matched: u64,
    /// Catalog rows that matched only after the generic-name normalization.
    pub generic_matches: u64,
    pub nodes: u64,
    pub steps: u64,
    pub sites: u64,
    pub constraints: u64,
    pub local_facts: u64,
    pub applies: u64,
    pub callee_rows_read: u64,
    pub callee_rows_inst: u64,
    /// The largest callee summary that this function read: callee and rows.
    pub largest_callee: String,
    pub largest_callee_rows: u64,
    pub rows: u64,
    pub frames: u64,
    pub frame_members: u64,
    pub derivations_allocated: u64,
    pub derivations_copied: u64,
    pub heap_pushes: u64,
    /// The solve time per local fact, in microseconds.
    pub microseconds_per_fact: f64,
}

/// One cut site of `row_limit_cuts_on_findings`: a (function, port
/// pair, node) that a written finding names in a `row limit` cut hop.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct JRowLimitCutOnFinding {
    pub function: String,
    pub fid: u32,
    pub file: String,
    pub line: u32,
    /// The port the hop names, as the hop text names it (`n86`).
    pub node: String,
    /// The (input port, output port) pair, as the hop text names it.
    pub pair: String,
    /// The arms that stamped at the site, by letter, with their counts.
    pub arms: BTreeMap<String, u64>,
    /// The findings whose route names this site.
    pub findings: u64,
    /// The findings of tier 2 whose every cut hop names this site.
    pub findings_tier2_only: u64,
    pub first_pair_exact: u64,
    pub first_pair_base: u64,
    pub first_facts: u64,
    pub last_pair_exact: u64,
    pub last_pair_base: u64,
    pub last_facts: u64,
    pub limit_paths_per_pair: u64,
    pub limit_rows_per_function: u64,
    pub limit_overflow_rows_per_pair: u64,
    pub limit_paths_per_node: u64,
}

/// One top site of `row_limit_cuts_top`: the (function, port pair) with
/// the arms that stamped there, and the sizes at the first cut.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct JRowLimitCutSite {
    /// The function that holds the pair.
    pub function: String,
    /// The (input port, output port) of the pair, as `Debug` names them.
    pub pair: String,
    /// The arms that stamped at the site, by letter, with their counts.
    pub arms: BTreeMap<String, u64>,
    /// The stamps of the site over all arms.
    pub total: u64,
    /// The exact keys of the pair at the first cut.
    pub pair_exact: u64,
    /// The base rows of the pair at the first cut.
    pub pair_base: u64,
    /// The facts of the function at the first cut.
    pub facts: u64,
    /// The limits in force at the first cut.
    pub limit_paths_per_pair: u64,
    pub limit_rows_per_function: u64,
    pub limit_overflow_rows_per_pair: u64,
    pub limit_paths_per_node: u64,
}

/// The exact split of the solve phase: setup, work loop and export over all
/// functions, the time outside the function solves, and the self-checks.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct SolveTimes {
    /// Function solves (a function that a component solved in several rounds
    /// appears once per round).
    pub solves: u64,
    pub setup_seconds: f64,
    pub work_seconds: f64,
    pub export_seconds: f64,
    /// Time in the solve loop that no function solve took: the progress
    /// report, the `deps` check per round, the store of each new summary,
    /// and the drop of each function's solve state.
    pub outside_seconds: f64,
    /// The named sub-parts of the setup over all functions; they sum to
    /// `setup_seconds` apart from the clock reads.
    pub setup_state_seconds: f64,
    pub setup_nodes_seconds: f64,
    pub setup_steps_seconds: f64,
    pub setup_sites_seconds: f64,
    /// Setup: the match against the catalog per site, without the reads of
    /// the callee rows.
    pub setup_catalog_seconds: f64,
    /// Setup: the rows that the callee summaries give, read and cloned.
    pub setup_callee_rows_seconds: f64,
    /// Setup minus its named parts (the per-function state, the
    /// same-union/seeds/roles, the step constraints, the call sites). The
    /// sites part carries the catalog match and the reads of the callee rows
    /// as sub-parts; the small rest of it is the instance wiring and the
    /// clock reads.
    pub setup_unexplained_seconds: f64,
    /// Export minus its named sub-parts (rows, guards, frames, the compare
    /// with the summary of the round before).
    pub export_unexplained_seconds: f64,
    /// The solve phase time that the split covers.
    pub solve_seconds: f64,
    /// The named sub-parts must explain at least 90 % of the setup and of
    /// the export; this names the two shares.
    pub setup_explained_share: f64,
    pub export_explained_share: f64,
    /// setup + work + export + outside against the solve phase time.
    pub accounted_share: f64,
    /// The exact work-loop time of all functions, and the estimate from the
    /// sampled timers that do not overlap (the apply_* timers and heap_pop;
    /// the estimate is sampled_ns * 64).
    pub work_loop_sampled_seconds: f64,
}

/// The distributions of the per-function measures of the solve, and the share
/// of the solve time that the most expensive functions take.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct FunctionTime {
    pub solve_seconds: Dist,
    pub local_facts: Dist,
    pub applies_per_fact: Dist,
    pub callee_rows_read_per_site: Dist,
    pub top10_share: f64,
    pub top100_share: f64,
}

/// One measured event: how often it happened, and the time that the sampled
/// measurements of it took. `nested_in` names the timers that this timer can
/// sit inside, so that nobody adds the times of nested events twice.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Sampled {
    pub count: u64,
    pub sampled_ns: u64,
    #[serde(default)]
    pub nested_in: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Levels {
    pub sites: u64,
    pub body: u64,
    pub model: u64,
    /// Sites with a callee that a row of a layer above the base layer models
    /// (a part of `model`).
    #[serde(default)]
    pub model_curated: u64,
    pub typed_default: u64,
    /// Sites at the typed default level that also have a row through the
    /// wider default (a part of `typed_default`).
    pub leaf_out: u64,
    pub function_value: u64,
    pub share_body: f64,
    pub share_model: f64,
    #[serde(default)]
    pub share_model_curated: f64,
    pub share_typed_default: f64,
    pub share_leaf_out: f64,
    pub share_function_value: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct JStats {
    pub functions: u64,
    pub functions_with_body: u64,
    pub rows_per_function: Quantiles,
    /// Summary rows by the kind of the input port and of the output port.
    #[serde(default)]
    pub rows_by_ports: BTreeMap<String, u64>,
    pub barrier_cut_by_class: BTreeMap<String, u64>,
    /// The same cuts with the barrier named: class -> {barrier name ->
    /// count}. The position cut counts under `position`. The counts are of MARKED findings — a finding the class
    /// would cut is kept and counted, not dropped.
    #[serde(default)]
    pub barrier_cut_by_name: BTreeMap<String, BTreeMap<String, u64>>,
    /// The findings that pass their class (plain, or the class has no
    /// barrier list, AND the required position is possible).
    #[serde(default)]
    pub findings_passing: u64,
    /// The findings by sink class: every finding counts here, kept or
    /// marked — with `sinks_of` one sink row reports under two classes.
    #[serde(default)]
    pub findings_by_class: BTreeMap<String, u64>,
    /// The marked findings by class and name: a finding the class would
    /// cut is kept and counted (the value types, `position` for a missing
    /// required position). The profile picks, not the walk.
    #[serde(default)]
    pub findings_marked_by_class: BTreeMap<String, BTreeMap<String, u64>>,
    /// The findings whose cheapest route would not pass the class while a
    /// dearer route passes.
    #[serde(default)]
    pub findings_plain_behind_typed: u64,
    /// The first 200 of them as "source file:line -> sink file:line
    /// (class)".
    #[serde(default)]
    pub findings_plain_behind_typed_sites: Vec<String>,
    /// The five largest summaries: function and rows.
    #[serde(default)]
    pub largest_summaries: Vec<String>,
    pub widened_functions: u64,
    pub widened_share: f64,
    /// Callees whose rows of a lower layer a higher layer replaced.
    #[serde(default)]
    pub replaced_callees: Vec<String>,
    /// The sink sites (file:line, callee, class) of the functions defaulted
    /// by the facts bound: the defaulted function keeps no frames, so its
    /// internal findings are lost; the list states what the stopped solve
    /// held. The count is `events.sinks_unsolved_by_bound`.
    #[serde(default)]
    pub sinks_unsolved_by_bound: Vec<String>,
    /// The fact census of the functions that crossed the facts bound, one
    /// entry per crossing. The count is `events.bound_census`.
    #[serde(default)]
    pub bound_census: Vec<crate::solve::BoundCensus>,
    /// `row limit` cut hops by the arm that wrote them (A the pair
    /// budget, B the function cap, C the base-row bound, D the deep
    /// form, E the eviction of a traded exact key, F the re-widen).
    #[serde(default)]
    pub row_limit_cuts_by_arm: BTreeMap<String, u64>,
    /// The top 50 (function, port pair) sites by `row limit` cuts, each
    /// with its arm counts and the sizes at the first cut.
    #[serde(default)]
    pub row_limit_cuts_top: Vec<JRowLimitCutSite>,
    /// The cut sites that written findings name in a `row limit` cut
    /// hop: the arms, the findings that name each site, how many of
    /// them are tier 2 only because of it, and the first- and last-cut
    /// sizes.
    #[serde(default)]
    pub row_limit_cuts_on_findings: Vec<JRowLimitCutOnFinding>,
    /// The names of the functions defaulted at the memory limit. The count
    /// is `events.functions_defaulted_by_memory`.
    #[serde(default)]
    pub functions_defaulted_by_memory: Vec<String>,
    /// The function whose summary holds the most open call ports (the
    /// count is `solver.open_ports_max_per_function`).
    #[serde(default)]
    pub open_ports_max_function: String,
    pub levels: Levels,
    pub events: BTreeMap<String, u64>,
    /// The wall time of the phases of the run, in seconds. The memory checks
    /// and the progress lines that ran inside a phase are subtracted from it
    /// and reported under `memory_and_progress`. `other` is the wall time
    /// minus the phases; it must stay under 2 % of the wall time.
    #[serde(default)]
    pub phase_times_seconds: BTreeMap<String, f64>,
    /// The functions with the largest solve wall time.
    #[serde(default)]
    pub top_functions: Vec<TopFn>,
    /// The exact split of the solve phase and its self-checks.
    #[serde(default)]
    pub solve_times: SolveTimes,
    /// The functions with the largest solve wall time per local fact.
    #[serde(default)]
    pub top_functions_per_fact: Vec<TopFnPerFact>,
    /// The distributions of the per-function measures of the solve.
    #[serde(default)]
    pub function_time: FunctionTime,
    /// How the openings grew per function: the log2 histograms of the made
    /// nodes and of the facts over the static size S, and the top 20
    /// functions by each ratio. It sets a later bound; it changes no result.
    #[serde(default)]
    pub opening_progress: crate::solve::OpeningProgress,
    /// The measured events: the exact count, and the sampled time in
    /// nanoseconds. Each timer measured every 64th occurrence, so the
    /// estimate for the total time of one event is `sampled_ns * 64`.
    #[serde(default)]
    pub sampled_events: BTreeMap<String, Sampled>,
    pub findings: u64,
    pub tier1: u64,
    pub tier2: u64,
    pub wall_seconds: f64,
    /// The memory census: the large stores with their elements and bytes.
    #[serde(default)]
    pub memory_census: Vec<crate::solve::MemoryLine>,
    /// The state of the solver: the counters of the component rounds and of
    /// the limit events, copied out of `events` under one name.
    #[serde(default)]
    pub solver: BTreeMap<String, u64>,
    /// Findings whose source function no call reaches from an entry, by the
    /// label of the source rule. OUTPUT ONLY: the findings are kept.
    #[serde(default)]
    pub seeds_dead: BTreeMap<String, u64>,
    /// Call arguments that a call passed beyond the declared parameters of
    /// the callee (JavaScript drops them); they bind to nothing.
    #[serde(default)]
    pub call_args_dropped: u64,
    /// Hits of the frame walk that lost to the finding of the same
    /// (source site, sink site, sink rule): one finding stands for them.
    #[serde(default)]
    pub findings_merged: u64,
    /// The tier 2 findings whose guess set names a call of a function value
    /// (`calls`, or a collapsed set that replaced one), by the function that
    /// calls the value — the function where the opening was made. Top 10.
    #[serde(default)]
    pub calls_findings_by_opening_function: BTreeMap<String, u64>,
    /// The 10 functions with the most made nodes: (name, static nodes, made
    /// nodes). A made count far above the static size names the function
    /// whose openings grew.
    #[serde(default)]
    pub largest_made_functions: Vec<String>,
    pub peak_rss_bytes: u64,
}

fn quantiles(mut v: Vec<f64>) -> Quantiles {
    if v.is_empty() {
        return Quantiles {
            median: 0.0,
            p90: 0.0,
            p99: 0.0,
            max: 0.0,
        };
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let at = |q: f64| v[(((v.len() as f64) * q).ceil() as usize).clamp(1, v.len()) - 1];
    Quantiles {
        median: at(0.5),
        p90: at(0.9),
        p99: at(0.99),
        max: *v.last().unwrap(),
    }
}

/// The level of each call site of the functions with a body: the best level
/// among its candidates.
pub fn callee_levels(prog: &Program, cat: &Catalog, leaf_out_sites: &BTreeSet<u32>) -> Levels {
    let (mut sites, mut body, mut model, mut dflt, mut fv) = (0u64, 0u64, 0u64, 0u64, 0u64);
    let mut curated = 0u64;
    let mut leaf_out = 0u64;
    for (fi, f) in prog.funcs.iter().enumerate().filter(|(_, f)| f.has_body()) {
        for (si, site) in f.flow.sites.iter().enumerate() {
            sites += 1;
            if site.dispatch() == Dispatch::FuncValue {
                fv += 1;
                continue;
            }
            let mut best = 3;
            let mut best_curated = false;
            for c in &f.sites[si].candidates {
                let lvl = match c.callee {
                    Callee::Func(g) if prog.funcs[g as usize].has_body() => 0,
                    other => {
                        let name = prog.callee_name(other);
                        let method = f.sites[si].interface_method.as_deref();
                        if cat.models(name)
                            || method.is_some_and(|m| cat.models(m))
                            || f.sites[si].like.is_some()
                        {
                            if cat.models_above_base(name)
                                || method.is_some_and(|m| cat.models_above_base(m))
                            {
                                best_curated = true;
                            }
                            1
                        } else {
                            2
                        }
                    }
                };
                best = best.min(lvl);
            }
            match best {
                0 => body += 1,
                1 => {
                    model += 1;
                    if best_curated {
                        curated += 1;
                    }
                }
                _ => {
                    dflt += 1;
                    if leaf_out_sites.contains(&prog.site_gid(fi as u32, si as u32)) {
                        leaf_out += 1;
                    }
                }
            }
        }
    }
    let share = |n: u64| {
        if sites == 0 {
            0.0
        } else {
            n as f64 / sites as f64
        }
    };
    Levels {
        sites,
        body,
        model,
        model_curated: curated,
        typed_default: dflt,
        leaf_out,
        function_value: fv,
        share_body: share(body),
        share_model: share(model),
        share_model_curated: share(curated),
        share_typed_default: share(dflt),
        share_leaf_out: share(leaf_out),
        share_function_value: share(fv),
    }
}

/// The nanoseconds the memory checks took so far (measured exactly, see
/// `mem::peak_rss_bytes`).
pub(crate) fn mem_check_ns() -> u64 {
    crate::probe::snapshot()
        .iter()
        .find(|(n, _, _)| *n == "memory_check")
        .map(|x| x.2)
        .unwrap_or(0)
}

/// The clock of a run: how long each part took.
pub(crate) struct RunTimes {
    pub start: Instant,
    pub load_ns: u64,
    pub catalog_ns: u64,
    pub setup_solver_ns: u64,
    pub solve_wall_ns: u64,
    pub findings_wall_ns: u64,
    pub convert_ns: u64,
    pub write_json_ns: u64,
    pub write_file_ns: u64,
    /// The memory checks and the progress lines inside the solve.
    pub checks_in_solve_ns: u64,
    /// The memory checks and the progress lines inside the findings pass.
    pub checks_in_findings_ns: u64,
}

/// A finished run, as the statistics read it.
pub(crate) struct Run<'r, 'p> {
    pub solver: &'r Solver<'p, MinSets>,
    pub findings: &'r [Finding],
    pub row_limit_cuts: &'r [RowLimitCutOnFinding],
    pub threads: usize,
    pub times: RunTimes,
    /// The size of the written findings file.
    pub findings_bytes: u64,
    /// The bytes of the largest finding while it was written.
    pub writer_peak: u64,
}

/// All statistics of a run. It also says on stderr what does not add up.
pub(crate) fn stats_of(run: &Run) -> JStats {
    let stats_start = Instant::now();
    let (sv, fs) = (run.solver, run.findings);
    let (prog, cat, st) = (sv.prog, sv.cat, &sv.stats);
    let rows: Vec<f64> = sv
        .summaries
        .iter()
        .flatten()
        .map(|s| s.rows.len() as f64)
        .collect();
    let with_body = prog.funcs.iter().filter(|f| f.has_body()).count() as u64;
    let marks = marks_of(prog, cat, fs);
    let mut events = BTreeMap::new();
    solver_events(sv, &mut events);
    mark_events(&marks, &mut events);
    pair_events(sv, &mut events);
    row_limit_events(sv, run.row_limit_cuts, &mut events);
    findings_pass_events(sv, &mut events);
    call_graph_events(sv, &mut events);
    guess_events(sv, fs, &mut events);
    weight_events(sv, &mut events);
    let (phase_times_seconds, solve_ns) = phase_times(run, stats_start.elapsed().as_nanos() as u64);
    let top_functions = top_functions(sv);
    let solve_times = solve_times(sv, solve_ns, run.threads);
    let top_functions_per_fact = top_functions_per_fact(sv);
    if sv.progress.is_some() {
        print_top_functions_per_fact(&top_functions_per_fact);
    }
    let events_of_the_solver = events_of_the_solver(&events);
    JStats {
        functions: prog.funcs.len() as u64,
        functions_with_body: with_body,
        rows_per_function: quantiles(rows),
        rows_by_ports: sv.row_census().0,
        barrier_cut_by_class: {
            let mut m = st.barrier_cut_by_class.clone();
            for (k, v) in sv.barrier_cuts.borrow().iter() {
                *m.entry(k.clone()).or_insert(0) += v;
            }
            m
        },
        barrier_cut_by_name: {
            let mut m = st.barrier_cut_by_name.clone();
            for (k, v) in sv.barrier_cuts_by_name.borrow().iter() {
                let e = m.entry(k.clone()).or_default();
                for (n, c) in v.iter() {
                    *e.entry(n.clone()).or_insert(0) += c;
                }
            }
            m
        },
        findings_passing: marks.passing,
        findings_by_class: marks.by_class,
        findings_marked_by_class: marks.marked,
        findings_plain_behind_typed: marks.behind_sites.len() as u64,
        findings_plain_behind_typed_sites: marks.behind_sites,
        largest_summaries: sv
            .row_census()
            .1
            .iter()
            .map(|(n, v)| format!("{v} {n}"))
            .collect(),
        widened_functions: st.widened_functions.len() as u64,
        widened_share: if with_body == 0 {
            0.0
        } else {
            st.widened_functions.len() as f64 / with_body as f64
        },
        replaced_callees: cat
            .replaced
            .iter()
            .map(|r| {
                format!(
                    "{} (summary rows {}, neutral rows {})",
                    r.callee, r.summary_rows, r.neutral_rows
                )
            })
            .collect(),
        sinks_unsolved_by_bound: st.sinks_unsolved_by_bound.clone(),
        functions_defaulted_by_memory: st.functions_defaulted_by_memory.clone(),
        bound_census: st.bound_census.clone(),
        row_limit_cuts_on_findings: run.row_limit_cuts.iter().map(cut_on_finding).collect(),
        row_limit_cuts_by_arm: st
            .row_limit_cuts_by_arm
            .iter()
            .map(|(k, v)| (k.to_string(), *v))
            .collect(),
        row_limit_cuts_top: largest_row_limit_cuts(sv),
        levels: callee_levels(prog, cat, &st.leaf_out_sites),
        open_ports_max_function: st.open_ports_max_function.clone(),
        events,
        phase_times_seconds,
        top_functions,
        solve_times,
        top_functions_per_fact,
        function_time: function_time(&sv.fn_times),
        opening_progress: crate::solve::opening_progress(prog, &sv.fn_times),
        sampled_events: sampled_events(),
        findings: fs.len() as u64,
        tier1: fs.iter().filter(|f| f.tier == 1).count() as u64,
        tier2: fs.iter().filter(|f| f.tier == 2).count() as u64,
        wall_seconds: run.times.start.elapsed().as_secs_f64(),
        peak_rss_bytes: peak_rss_bytes(),
        solver: events_of_the_solver,
        seeds_dead: {
            let mut dead: BTreeMap<String, u64> = BTreeMap::new();
            for f in fs.iter().filter(|f| !f.reached_from_entry) {
                let rule = cat.sources[f.source_rule as usize].label();
                *dead.entry(rule).or_default() += 1;
            }
            dead
        },
        call_args_dropped: st.call_args_dropped,
        findings_merged: sv.findings_merged.get(),
        calls_findings_by_opening_function: calls_by_opening_function(prog, fs),
        largest_made_functions: st
            .largest_made_functions
            .iter()
            .map(|(n, s, m)| format!("{m} made, {s} static: {n}"))
            .collect(),
        memory_census: memory_census(run),
    }
}

/// What the marks of the findings say. A finding passes its class when it is
/// plain (or the class has no barrier list) and the required position is
/// possible. A marked finding is counted, not dropped.
#[derive(Default)]
struct Marks {
    passing: u64,
    by_class: BTreeMap<String, u64>,
    marked: BTreeMap<String, BTreeMap<String, u64>>,
    /// The first 200 findings with a plain route behind a marked one.
    behind_sites: Vec<String>,
}

fn marks_of(prog: &Program, cat: &Catalog, fs: &[Finding]) -> Marks {
    let mut m = Marks::default();
    for f in fs {
        *m.by_class.entry(f.sink_class.clone()).or_insert(0) += 1;
        let ci = cat.classes.iter().position(|c| c == &f.sink_class);
        let barrier_empty = ci.is_none_or(|i| cat.class_barriers[i].is_empty());
        let req = ci.map_or(0, |i| cat.class_requires_position[i]);
        let passes = (f.plain || barrier_empty) && (req == 0 || f.position_ok);
        if passes {
            m.passing += 1;
        } else {
            let e = m.marked.entry(f.sink_class.clone()).or_default();
            for n in &f.value_types {
                *e.entry(n.clone()).or_insert(0) += 1;
            }
            if !f.position_ok {
                *e.entry("position".to_string()).or_insert(0) += 1;
            }
        }
        if f.behind_typed && m.behind_sites.len() < 200 {
            let j = finding_json(prog, cat, f);
            m.behind_sites.push(format!(
                "{}:{} -> {}:{} ({})",
                j.source.file, j.source.line, j.sink.file, j.sink.line, j.sink.class
            ));
        }
    }
    m
}

type Events = BTreeMap<String, u64>;

/// What the solve counted.
fn solver_events(sv: &Solver<MinSets>, events: &mut Events) {
    let (prog, cat, st) = (sv.prog, sv.cat, &sv.stats);
    events.insert("path_cuts".to_string(), st.path_cuts);
    events.insert("over_guesses".to_string(), st.over_guesses);
    events.insert("order_limits".to_string(), st.order_limits);
    events.insert("paths_per_node".to_string(), st.paths_per_node);
    events.insert("rows_per_function".to_string(), st.rows_per_function);
    events.insert("widened_by_prefix".to_string(), st.widened_by_prefix);
    events.insert("widened_to_deep".to_string(), st.widened_to_deep);
    events.insert("pair_rows_kept_exact".to_string(), st.pair_rows_kept_exact);
    events.insert(
        "catalog_matched_generic".to_string(),
        st.catalog_matched_generic,
    );
    events.insert(
        "findings_widened_only".to_string(),
        sv.findings_widened_only.get(),
    );
    events.insert("function_value_depth".to_string(), st.function_value_depth);
    if sv.limits.function_places {
        events.insert("place_passes".to_string(), st.place_passes);
        events.insert("place_solves".to_string(), st.place_solves);
        events.insert("place_seeds".to_string(), st.place_seeds);
        for (kind, n) in &st.place_answers {
            events.insert(format!("place_answers_{kind}"), *n);
        }
        events.insert("place_pass_limit".to_string(), st.place_pass_limit);
        events.insert(
            "function_values_without_body".to_string(),
            sv.values_without_body(),
        );
        for (kind, n) in sv.value_call_census() {
            events.insert(format!("function_value_calls_{kind}"), n);
        }
    }
    events.insert("scc_round_limit".to_string(), st.scc_round_limit);
    events.insert("scc_work_limit".to_string(), st.scc_work_limit);
    events.insert("scc_coarse_steps".to_string(), st.scc_coarse_steps);
    events.insert("scc_rounds".to_string(), st.scc_rounds);
    events.insert("scc_max_rounds".to_string(), st.scc_max_rounds);
    events.insert(
        "scc_components_over_two".to_string(),
        st.scc_components_over_two,
    );
    events.insert("scc_widened_pairs".to_string(), st.scc_widened_pairs);
    events.insert("weight_truncations".to_string(), st.weight_truncations);
    events.insert("fair_share_calls".to_string(), st.fair_share_calls);
    events.insert("fair_share_pairs".to_string(), st.fair_share_pairs);
    events.insert("fair_share_rows".to_string(), st.fair_share_rows);
    events.insert("overflow_dominated".to_string(), st.overflow_dominated);
    events.insert("evicted_rearrivals".to_string(), st.evicted_rearrivals);
    events.insert("evicted_readmissions".to_string(), st.evicted_readmissions);
    events.insert("evicted_reevictions".to_string(), st.evicted_reevictions);
    events.insert(
        "evicted_rearrival_derivs".to_string(),
        st.evicted_rearrival_derivs,
    );
    for (kind, n) in &st.exact_rows_by_source_port {
        events.insert(format!("exact_rows_by_source_port.{kind}"), *n);
    }
    for (kind, n) in &st.base_rows_by_source_port {
        events.insert(format!("base_rows_by_source_port.{kind}"), *n);
    }
    for (site, n) in &st.evictions_by_site {
        events.insert(format!("evictions_by_site_{}", site), *n);
    }
    events.insert(
        "weight_trunc_events".to_string(),
        crate::algebra::trunc_events(),
    );
    events.insert(
        "weight_trunc_sets_dropped".to_string(),
        crate::algebra::trunc_sets_dropped(),
    );
    events.insert(
        "weight_trunc_in_max".to_string(),
        crate::algebra::trunc_in_max(),
    );
    events.insert("openings".to_string(), st.openings);
    events.insert("openings_reused".to_string(), st.openings_reused);
    events.insert("opening_depth_max".to_string(), st.opening_depth_max);
    events.insert("openings_cut".to_string(), st.openings_cut);
    events.insert(
        "values_of_other_signature".to_string(),
        st.values_of_other_signature,
    );
    events.insert("covered_arrivals".to_string(), st.covered_arrivals);
    events.insert("covered_facts".to_string(), st.covered_facts);
    events.insert("openings_defaulted".to_string(), st.openings_defaulted);
    events.insert(
        "nodes_made_by_defaults".to_string(),
        st.nodes_made_by_defaults,
    );
    events.insert("instances_made".to_string(), st.instances_made);
    events.insert("open_ports".to_string(), st.open_ports);
    events.insert(
        "open_ports_max_per_function".to_string(),
        st.open_ports_max_per_function,
    );
    events.insert("open_ports_cut".to_string(), st.open_ports_cut);
    events.insert(
        "wrapper_sink_dropped".to_string(),
        sv.wrapper_sink_dropped.get(),
    );
    // The sink-row families (`sinks_of`): the solve carries one row per
    // family, and the per-class decision happens when the findings are
    // written. `sink_family_classes` minus `sink_rows` is the row
    // copies that the solve does not walk.
    events.insert("sink_rows".to_string(), cat.sinks.len() as u64);
    events.insert(
        "sink_rows_shared".to_string(),
        cat.sinks.iter().filter(|s| s.family.len() > 1).count() as u64,
    );
    events.insert(
        "sink_family_classes".to_string(),
        cat.sinks.iter().map(|s| s.family.len() as u64).sum::<u64>(),
    );
    events.insert(
        "nodes_made_by_openings".to_string(),
        st.nodes_made_by_openings,
    );
    events.insert("open_node_guard".to_string(), st.open_node_guard);
    events.insert(
        "functions_resolved_without_openings".to_string(),
        st.functions_resolved_without_openings,
    );
    if st.functions_resolved_without_object_writes > 0 {
        events.insert(
            "functions_resolved_without_object_writes".to_string(),
            st.functions_resolved_without_object_writes,
        );
    }
    if st.functions_solved_coarse > 0 {
        events.insert(
            "functions_solved_coarse".to_string(),
            st.functions_solved_coarse,
        );
    }
    events.insert(
        "functions_defaulted_by_bound".to_string(),
        st.functions_defaulted_by_bound,
    );
    events.insert(
        "functions_defaulted_by_memory".to_string(),
        st.functions_defaulted_by_memory.len() as u64,
    );
    events.insert(
        "sinks_unsolved_by_bound".to_string(),
        st.sinks_unsolved_by_bound.len() as u64,
    );
    events.insert("const_test_marks".to_string(), st.const_test_marks);
    events.insert("bound_census".to_string(), st.bound_census.len() as u64);
    events.insert(
        "fn_value_facts_dropped_at_widen".to_string(),
        st.fn_value_facts_dropped_at_widen,
    );
    events.insert("barrier_unknown_path".to_string(), st.barrier_unknown_path);
    events.insert("guards_on_non_copy".to_string(), prog.guards_on_non_copy);
    events.insert("rows_over_body".to_string(), st.rows_over_body);
    events.insert(
        "iface_default_skipped".to_string(),
        st.iface_default_skipped,
    );
    events.insert("barrier_types_unseen".to_string(), cat.barrier_types_unseen);
    events.insert(
        "const_test_mark_sites".to_string(),
        st.const_test_mark_sites.len() as u64,
    );
    events.insert("origin_test_fixes".to_string(), st.origin_test_fixes);
    events.insert(
        "origin_test_fix_sites".to_string(),
        st.origin_test_fix_sites.len() as u64,
    );
    events.insert(
        "field_rows_matched".to_string(),
        st.field_rows_matched.values().sum::<u64>(),
    );
    events.insert(
        "field_rows_not_applicable".to_string(),
        st.field_rows_not_applicable,
    );
    events.insert("field_sources_made".to_string(), st.field_sources_made);
    events.insert("field_sink_hits".to_string(), st.field_sink_hits);
    events.insert(
        "field_labels_applied".to_string(),
        st.field_labels_applied.values().sum::<u64>(),
    );
    events.insert("local_facts".to_string(), st.local_facts);
    events.insert("local_applies".to_string(), st.local_applies);
    events.insert("derivations".to_string(), sv.arena.len() as u64);
    events.insert("guess_set_collapsed".to_string(), collapsed_events());
}

/// The findings by the marks of their classes.
fn mark_events(marks: &Marks, events: &mut Events) {
    events.insert("findings_passing".to_string(), marks.passing);
    events.insert(
        "findings_total".to_string(),
        marks.by_class.values().sum::<u64>(),
    );
    events.insert(
        "findings_marked".to_string(),
        marks
            .marked
            .values()
            .map(|m| m.values().sum::<u64>())
            .sum::<u64>(),
    );
    events.insert(
        "findings_plain_behind_typed".to_string(),
        marks.behind_sites.len() as u64,
    );
    events.insert(
        "findings_plain_behind_typed_sites".to_string(),
        marks.behind_sites.len() as u64,
    );
}

/// The shape of the rows: the keys of one (input, output) pair, as the
/// maximum and the 99th percentile over all pairs of all solves.
fn pair_events(sv: &Solver<MinSets>, events: &mut Events) {
    let hist = &sv.stats.pair_paths_hist;
    let total: u64 = hist.iter().sum();
    let max = hist
        .iter()
        .enumerate()
        .rev()
        .find(|(_, c)| **c > 0)
        .map(|(i, _)| i as u64)
        .unwrap_or(0);
    let mut acc = 0u64;
    let mut p99 = 0u64;
    for (i, c) in hist.iter().enumerate() {
        acc += c;
        if acc * 100 >= total * 99 {
            p99 = i as u64;
            break;
        }
    }
    events.insert("pair_paths_max".to_string(), max);
    events.insert("pair_paths_p99".to_string(), p99);
}

/// The cuts of the row limits: by arm, and on the routes of findings.
fn row_limit_events(
    sv: &Solver<MinSets>,
    row_limit_cuts: &[RowLimitCutOnFinding],
    events: &mut Events,
) {
    let st = &sv.stats;
    for (arm, n) in &st.row_limit_cuts_by_arm {
        events.insert(format!("row_limit_cuts_by_arm_{}", arm), *n);
    }
    events.insert(
        "row_limit_cuts_on_findings".to_string(),
        row_limit_cuts.len() as u64,
    );
    events.insert(
        "row_limit_cuts_on_findings_tier2_only".to_string(),
        row_limit_cuts
            .iter()
            .map(|s| s.findings_tier2_only)
            .sum::<u64>(),
    );
    let arm_n = |a: &str| st.row_limit_cuts_by_arm.get(a).copied().unwrap_or(0);
    eprintln!(
        "row limit cuts by arm: A {}, B {}, C {}, D {}, E {}, F {}",
        arm_n("A"),
        arm_n("B"),
        arm_n("C"),
        arm_n("D"),
        arm_n("E"),
        arm_n("F"),
    );
    for (kind, n) in &st.cut_findings {
        events.insert(
            format!("findings_with_cut_{}", kind.replace(' ', "_")),
            *n as u64,
        );
    }
    for (kind, n) in &st.glue_findings {
        events.insert(
            format!("findings_tier1_with_glue_{}", kind.replace('-', "_")),
            *n as u64,
        );
    }
}

/// The work of the findings pass: the global step and the frame walks.
fn findings_pass_events(sv: &Solver<MinSets>, events: &mut Events) {
    let g = sv.global.get();
    events.insert("global_facts".to_string(), g.facts);
    events.insert("global_chains".to_string(), g.chains);
    events.insert("global_applies".to_string(), g.applies);
    events.insert("global_fact_limit".to_string(), g.fact_limit);
    let fr = sv.frames.get();
    events.insert("finding_seeds".to_string(), fr.seeds);
    events.insert("seeds_deduped".to_string(), fr.seeds_deduped);
    events.insert("frame_walks_run".to_string(), fr.walks_run);
    events.insert("frame_walk_cache_hits".to_string(), fr.walk_cache_hits);
    events.insert("frame_states_visited".to_string(), fr.states_visited);
    events.insert(
        "frame_walk_states_peak_bytes".to_string(),
        fr.walk_states_peak_bytes as u64,
    );
    events.insert("finding_cap".to_string(), fr.cap);
    let (nframes, members, max_members) = sv.frame_census();
    events.insert("frames".to_string(), nframes);
    events.insert("frame_members".to_string(), members);
    events.insert("max_frame_members".to_string(), max_members);
}

/// The call graph and the rows of the catalog at its sites.
fn call_graph_events(sv: &Solver<MinSets>, events: &mut Events) {
    let cg = sv.call_graph();
    events.insert("sites".to_string(), cg.sites as u64);
    events.insert(
        "sites_with_body_target".to_string(),
        cg.sites_with_body_target as u64,
    );
    events.insert(
        "interface_sites_with_body_target".to_string(),
        cg.interface_sites_with_body_target as u64,
    );
    events.insert("body_targets".to_string(), cg.body_targets as u64);
    events.insert(
        "catalog_rows_tested".to_string(),
        sv.fn_times.iter().map(|t| t.catalog_rows_tested).sum(),
    );
    events.insert(
        "catalog_rows_matched".to_string(),
        sv.fn_times.iter().map(|t| t.catalog_rows_matched).sum(),
    );
}

/// The rows and the findings that stand on a guess of one kind.
fn guess_events(sv: &Solver<MinSets>, fs: &[Finding], events: &mut Events) {
    let (prog, cat) = (sv.prog, sv.cat);
    let leaf_out_only = |sets: &[Vec<Guess>]| {
        !sets.is_empty()
            && sets
                .iter()
                .all(|s| s.iter().any(|g| matches!(g, Guess::LeafOut { .. })))
    };
    let rows_only = sv
        .summaries
        .iter()
        .flatten()
        .flat_map(|s| s.rows.iter())
        .filter(|r| !r.groups.is_empty() && r.groups.iter().all(|g| leaf_out_only(&g.w.all_sets())))
        .count() as u64;
    let findings_only = fs.iter().filter(|f| leaf_out_only(&f.guess_sets)).count() as u64;
    // Causes of the growth of findings, by cause, no change of meaning:
    // a guess set that holds a typed default on a callee whose catalog
    // rows are only source or sink rows (its inputs reach its results),
    // and a route that passes a DERIVE CONVERT of a number or bool
    // value. The row check reads the concrete callee name; a row on an
    // interface name alone is not counted here.
    let via_row_default = |sets: &[Vec<Guess>]| {
        sets.iter().flatten().any(|g| match g {
            Guess::Leaf { callee, .. } | Guess::LeafOut { callee, .. } => {
                let c = prog.callee_from_id(*callee);
                let name = prog.callee_name(c);
                cat.any_named(RuleKind::Source, name) || cat.any_named(RuleKind::Sink, name)
            }
            _ => false,
        })
    };
    events.insert(
        "findings_via_row_callee_default".to_string(),
        fs.iter().filter(|f| via_row_default(&f.guess_sets)).count() as u64,
    );
    let via_number_convert = |route: &[Rc<Hop>]| {
        route.iter().any(|h| {
            h.kind == HopKind::Step
                && h.text.starts_with("derive DeriveConvert")
                && h.fid != u32::MAX
                && h.step.into_iter().any(|s| {
                    let f = &prog.funcs[h.fid as usize];
                    let Some(st) = f.flow.steps.get(s as usize) else {
                        return false;
                    };
                    matches!(
                        f.flow.nodes[st.from as usize].type_class(),
                        crate::proto::TypeClass::TypeNumber | crate::proto::TypeClass::TypeBool
                    )
                })
        })
    };
    events.insert(
        "findings_via_number_convert".to_string(),
        fs.iter().filter(|f| via_number_convert(&f.route)).count() as u64,
    );
    events.insert("rows_only_through_leaf_out".to_string(), rows_only);
    events.insert("findings_only_through_leaf_out".to_string(), findings_only);
}

/// The size of the weights and the rows with a cut.
fn weight_events(sv: &Solver<MinSets>, events: &mut Events) {
    let has_cut = |r: &&Row<MinSets>| {
        r.groups
            .iter()
            .any(|g| g.w.cheapest().contains(&Guess::Widened))
    };
    let rows_with_cut = sv
        .summaries
        .iter()
        .flatten()
        .flat_map(|s| s.rows.iter())
        .filter(has_cut)
        .count() as u64;
    let functions_with_cut = sv
        .summaries
        .iter()
        .flatten()
        .filter(|s| s.rows.iter().any(|r| has_cut(&r)))
        .count() as u64;
    let (mut max_sets, mut max_guesses) = (0u64, 0u64);
    for r in sv.summaries.iter().flatten().flat_map(|s| s.rows.iter()) {
        for g in &r.groups {
            max_sets = max_sets.max(g.w.sets_count() as u64);
            for set in g.w.all_sets() {
                max_guesses = max_guesses.max(set.len() as u64);
            }
        }
    }
    events.insert("max_sets_per_row_weight".to_string(), max_sets);
    events.insert("max_guesses_per_set".to_string(), max_guesses);
    events.insert("summary_rows_with_cut".to_string(), rows_with_cut);
    events.insert("functions_with_summary_cut".to_string(), functions_with_cut);
}

/// The wall time of each phase in seconds, and the time of the solve in
/// nanoseconds. The memory checks and the progress lines that ran inside
/// the solve and the findings are subtracted from them and reported
/// under `memory_and_progress`, so the phases add up to the wall time.
fn phase_times(run: &Run, stats_events_ns: u64) -> (BTreeMap<String, f64>, u64) {
    let (sv, t) = (run.solver, &run.times);
    let ft = &sv.times;
    let memprog_solve = t.checks_in_solve_ns;
    let memprog_findings = t.checks_in_findings_ns;
    let solve_ns = t
        .solve_wall_ns
        .saturating_sub(ft.call_graph_ns.get() + ft.components_ns.get() + memprog_solve);
    let frames_ex_routes = ft
        .findings_frames_ns
        .get()
        .saturating_sub(ft.findings_routes_ns.get());
    // The findings pass beyond its internal timers: the state of the
    // frame walk that is dropped (the per-seed state vectors, the pooled
    // hits, the global step) and the move of the findings out of the
    // dedup map. The memory checks and the progress lines that ran
    // inside the pass are part of its wall time, so they come off here
    // and stand alone under `memory_and_progress`.
    let findings_inner_ns = ft.findings_scan_ns.get()
        + ft.findings_global_ns.get()
        + ft.findings_seeds_ns.get()
        + frames_ex_routes
        + ft.findings_routes_ns.get();
    let findings_tail_ns = t
        .findings_wall_ns
        .saturating_sub(findings_inner_ns + memprog_findings);
    let known_ns = t.load_ns
        + t.catalog_ns
        + t.setup_solver_ns
        + ft.call_graph_ns.get()
        + ft.components_ns.get()
        + solve_ns
        + t.findings_wall_ns
        + memprog_solve
        + t.convert_ns
        + stats_events_ns
        + t.write_json_ns
        + t.write_file_ns;
    let wall_ns = t.start.elapsed().as_nanos() as u64;
    let other_ns = wall_ns as i64 - known_ns as i64;
    let other_s = other_ns as f64 / 1e9;
    if other_s.abs() > 0.02 * (wall_ns as f64 / 1e9) {
        eprintln!(
            "flow: the phase times miss the wall time by {:.3} s (over 2 %)",
            other_s
        );
    }
    let mut phases: BTreeMap<String, f64> = BTreeMap::new();
    let mut put_phase = |k: &str, ns: u64| {
        phases.insert(k.to_string(), ns as f64 / 1e9);
    };
    put_phase("load", t.load_ns);
    put_phase("catalog", t.catalog_ns);
    put_phase("setup_solver", t.setup_solver_ns);
    put_phase("call_graph", ft.call_graph_ns.get());
    put_phase("components", ft.components_ns.get());
    put_phase("solve", solve_ns);
    put_phase("findings_scan", ft.findings_scan_ns.get());
    put_phase("findings_global_step", ft.findings_global_ns.get());
    put_phase("findings_seeds", ft.findings_seeds_ns.get());
    put_phase("findings_frame_walk", frames_ex_routes);
    put_phase("findings_routes", ft.findings_routes_ns.get());
    put_phase("findings_tail", findings_tail_ns);
    put_phase("memory_and_progress", memprog_solve + memprog_findings);
    put_phase("write_output", t.write_json_ns + t.write_file_ns);
    put_phase("write_output_json", t.write_json_ns);
    put_phase("write_output_file", t.write_file_ns);
    put_phase("findings_convert", t.convert_ns);
    put_phase("stats_events", stats_events_ns);
    put_phase("other", other_ns.max(0) as u64);
    put_phase("wall", wall_ns);
    if sv.progress.is_some() {
        eprintln!(
            "progress phase=times load={:.3}s catalog={:.3}s setup_solver={:.3}s call_graph={:.3}s components={:.3}s solve={:.3}s findings_scan={:.3}s findings_global={:.3}s findings_seeds={:.3}s findings_frames={:.3}s findings_routes={:.3}s findings_tail={:.3}s memory_and_progress={:.3}s write={:.3}s other={:.3}s wall={:.3}s",
            t.load_ns as f64 / 1e9,
            t.catalog_ns as f64 / 1e9,
            t.setup_solver_ns as f64 / 1e9,
            ft.call_graph_ns.get() as f64 / 1e9,
            ft.components_ns.get() as f64 / 1e9,
            solve_ns as f64 / 1e9,
            ft.findings_scan_ns.get() as f64 / 1e9,
            ft.findings_global_ns.get() as f64 / 1e9,
            ft.findings_seeds_ns.get() as f64 / 1e9,
            frames_ex_routes as f64 / 1e9,
            ft.findings_routes_ns.get() as f64 / 1e9,
            findings_tail_ns as f64 / 1e9,
            memprog_solve as f64 / 1e9 + memprog_findings as f64 / 1e9,
            (t.write_json_ns + t.write_file_ns) as f64 / 1e9,
            other_s,
            wall_ns as f64 / 1e9,
        );
        print_top_functions(sv);
    }
    (phases, solve_ns)
}

/// The solves, the longest first.
fn by_time(fn_times: &[FnTime]) -> Vec<&FnTime> {
    let mut top: Vec<&FnTime> = fn_times.iter().collect();
    top.sort_by(|a, b| b.wall_ns.cmp(&a.wall_ns).then_with(|| a.func.cmp(&b.func)));
    top
}

fn print_top_functions(sv: &Solver<MinSets>) {
    let prog = sv.prog;
    let top = by_time(&sv.fn_times);
    for t in top.iter().take(10) {
        eprintln!(
            "progress phase=top_functions {:.3}s setup={:.3}s loop={:.3}s export={:.3}s nodes={} steps={} sites={} constraints={} local_facts={} applies={} rows={} frame_members={} heap_pushes={} rounds={} path_cuts={} node_limit={} row_limit={} {}",
            t.wall_ns as f64 / 1e9,
            t.setup_ns as f64 / 1e9,
            t.work_ns as f64 / 1e9,
            (t.export_ns + t.export_compare_ns) as f64 / 1e9,
            t.nodes,
            t.steps,
            t.sites,
            t.constraints,
            t.local_facts,
            t.applies,
            t.rows,
            t.frame_members,
            t.heap_pushes,
            t.rounds,
            t.path_cuts,
            t.node_limit,
            t.row_limit,
            prog.funcs[t.func as usize].name,
        );
    }
}

/// The functions with the largest solve wall time.
fn top_functions(sv: &Solver<MinSets>) -> Vec<TopFn> {
    let prog = sv.prog;
    by_time(&sv.fn_times)
        .iter()
        .take(10)
        .map(|t| TopFn {
            function: prog.funcs[t.func as usize].name.clone(),
            solve_seconds: t.wall_ns as f64 / 1e9,
            setup_seconds: t.setup_ns as f64 / 1e9,
            work_seconds: t.work_ns as f64 / 1e9,
            export_seconds: (t.export_ns + t.export_compare_ns) as f64 / 1e9,
            setup_state_seconds: t.setup_state_ns as f64 / 1e9,
            setup_nodes_seconds: t.setup_nodes_ns as f64 / 1e9,
            setup_steps_seconds: t.setup_steps_ns as f64 / 1e9,
            setup_sites_seconds: t.setup_sites_ns as f64 / 1e9,
            setup_catalog_seconds: t.setup_catalog_ns as f64 / 1e9,
            setup_callee_rows_seconds: t.setup_callee_rows_ns as f64 / 1e9,
            catalog_rows_tested: t.catalog_rows_tested,
            catalog_rows_matched: t.catalog_rows_matched,
            generic_matches: t.generic_matches,
            nodes: t.nodes as u64,
            steps: t.steps as u64,
            sites: t.sites as u64,
            constraints: t.constraints as u64,
            local_facts: t.local_facts,
            applies: t.applies,
            rows: t.rows as u64,
            frame_members: t.frame_members as u64,
            heap_pushes: t.heap_pushes,
            rounds: t.rounds as u64,
            path_cuts: t.path_cuts,
            node_limit: t.node_limit,
            row_limit: t.row_limit,
        })
        .collect()
}

/// The distributions over all functions.
fn function_time(fn_times: &[FnTime]) -> FunctionTime {
    let top = by_time(fn_times);
    let total_solve: u64 = fn_times.iter().map(|t| t.wall_ns).sum();
    let top10_solve: u64 = top.iter().take(10).map(|t| t.wall_ns).sum();
    let top100_solve: u64 = top.iter().take(100).map(|t| t.wall_ns).sum();
    let share = |v: u64| {
        if total_solve == 0 {
            0.0
        } else {
            v as f64 / total_solve as f64
        }
    };
    FunctionTime {
        solve_seconds: dist(fn_times.iter().map(|t| t.wall_ns as f64 / 1e9).collect()),
        local_facts: dist(fn_times.iter().map(|t| t.local_facts as f64).collect()),
        applies_per_fact: dist(
            fn_times
                .iter()
                .map(|t| t.applies as f64 / t.local_facts.max(1) as f64)
                .collect(),
        ),
        callee_rows_read_per_site: dist(
            fn_times
                .iter()
                .map(|t| t.callee_rows as f64 / t.sites.max(1) as f64)
                .collect(),
        ),
        top10_share: share(top10_solve),
        top100_share: share(top100_solve),
    }
}

/// The exact split of the solve phase, with the self-checks.
fn solve_times(sv: &Solver<MinSets>, solve_ns: u64, threads: usize) -> SolveTimes {
    let setup_total: u64 = sv.fn_times.iter().map(|t| t.setup_ns).sum();
    let work_total: u64 = sv.fn_times.iter().map(|t| t.work_ns).sum();
    let export_total: u64 = sv
        .fn_times
        .iter()
        .map(|t| t.export_ns + t.export_compare_ns)
        .sum();
    let setup_named: u64 = sv
        .fn_times
        .iter()
        .map(|t| t.setup_state_ns + t.setup_nodes_ns + t.setup_steps_ns + t.setup_sites_ns)
        .sum();
    let export_named: u64 = sv
        .fn_times
        .iter()
        .map(|t| t.export_rows_ns + t.export_guards_ns + t.export_frames_ns + t.export_compare_ns)
        .sum();
    let outside_ns = sv.times.outside_ns.get();
    let setup_state_total: u64 = sv.fn_times.iter().map(|t| t.setup_state_ns).sum();
    let setup_nodes_total: u64 = sv.fn_times.iter().map(|t| t.setup_nodes_ns).sum();
    let setup_steps_total: u64 = sv.fn_times.iter().map(|t| t.setup_steps_ns).sum();
    let setup_sites_total: u64 = sv.fn_times.iter().map(|t| t.setup_sites_ns).sum();
    let setup_catalog_total: u64 = sv.fn_times.iter().map(|t| t.setup_catalog_ns).sum();
    let setup_callee_rows_total: u64 = sv.fn_times.iter().map(|t| t.setup_callee_rows_ns).sum();
    let solve_phase = solve_ns;
    let accounted = setup_total + work_total + export_total + outside_ns;
    let accounted_share = if solve_phase == 0 {
        1.0
    } else {
        accounted as f64 / solve_phase as f64
    };
    let setup_share = if setup_total == 0 {
        1.0
    } else {
        setup_named.min(setup_total) as f64 / setup_total as f64
    };
    let export_share = if export_total == 0 {
        1.0
    } else {
        export_named.min(export_total) as f64 / export_total as f64
    };
    // several threads have more time than the clock
    if threads == 1 && accounted_share.abs() - 1.0 > 0.02 {
        eprintln!(
            "flow: the solve split misses the solve phase by {:.1} % (over 2 %)",
            (accounted_share - 1.0) * 100.0
        );
    }
    if setup_share < 0.9 {
        eprintln!(
            "flow: the named setup sub-parts explain only {:.1} % of the setup",
            setup_share * 100.0
        );
    }
    if export_share < 0.9 {
        eprintln!(
            "flow: the named export sub-parts explain only {:.1} % of the export",
            export_share * 100.0
        );
    }
    let work_loop_sampled: u64 = {
        let snap = crate::probe::snapshot();
        let mut sum = 0u64;
        for (name, _count, ns) in &snap {
            if matches!(
                *name,
                "apply_step"
                    | "apply_call_body"
                    | "apply_call_model"
                    | "apply_call_default"
                    | "apply_func_value"
                    | "heap_pop"
            ) {
                sum += ns * 64;
            }
        }
        sum
    };
    let solve_times = SolveTimes {
        solves: sv.fn_times.len() as u64,
        setup_seconds: setup_total as f64 / 1e9,
        work_seconds: work_total as f64 / 1e9,
        export_seconds: export_total as f64 / 1e9,
        outside_seconds: outside_ns as f64 / 1e9,
        setup_state_seconds: setup_state_total as f64 / 1e9,
        setup_nodes_seconds: setup_nodes_total as f64 / 1e9,
        setup_steps_seconds: setup_steps_total as f64 / 1e9,
        setup_sites_seconds: setup_sites_total as f64 / 1e9,
        setup_catalog_seconds: setup_catalog_total as f64 / 1e9,
        setup_callee_rows_seconds: setup_callee_rows_total as f64 / 1e9,
        setup_unexplained_seconds: (setup_total as i64 - setup_named as i64).max(0) as f64 / 1e9,
        export_unexplained_seconds: (export_total as i64 - export_named as i64).max(0) as f64 / 1e9,
        solve_seconds: solve_phase as f64 / 1e9,
        setup_explained_share: setup_share,
        export_explained_share: export_share,
        accounted_share,
        work_loop_sampled_seconds: work_loop_sampled as f64 / 1e9,
    };
    if sv.progress.is_some() {
        eprintln!(
            "progress phase=solve_times functions={} setup={:.3}s loop={:.3}s export={:.3}s outside={:.3}s setup_state={:.3}s setup_nodes={:.3}s setup_steps={:.3}s setup_sites={:.3}s setup_catalog={:.3}s setup_callee_rows={:.3}s setup_unexplained={:.3}s export_unexplained={:.3}s solve_phase={:.3}s accounted={:.3}s setup_explained={:.1}% export_explained={:.1}% loop_sampled_est={:.3}s catalog_rows_tested={} catalog_rows_matched={}",
            sv.fn_times.len(),
            solve_times.setup_seconds,
            solve_times.work_seconds,
            solve_times.export_seconds,
            solve_times.outside_seconds,
            solve_times.setup_state_seconds,
            solve_times.setup_nodes_seconds,
            solve_times.setup_steps_seconds,
            solve_times.setup_sites_seconds,
            solve_times.setup_catalog_seconds,
            solve_times.setup_callee_rows_seconds,
            solve_times.setup_unexplained_seconds,
            solve_times.export_unexplained_seconds,
            solve_times.solve_seconds,
            setup_total as f64 / 1e9 + work_total as f64 / 1e9 + export_total as f64 / 1e9 + outside_ns as f64 / 1e9,
            setup_share * 100.0,
            export_share * 100.0,
            solve_times.work_loop_sampled_seconds,
            crate::catalog::pattern_tests(),
            crate::catalog::pattern_hits(),
        );
    }
    solve_times
}

/// What the solves of one function took together.
#[derive(Default)]
struct FnTotals {
    wall_ns: u64,
    setup_ns: u64,
    work_ns: u64,
    export_ns: u64,
    setup_state_ns: u64,
    setup_nodes_ns: u64,
    setup_steps_ns: u64,
    setup_sites_ns: u64,
    setup_catalog_ns: u64,
    setup_callee_rows_ns: u64,
    catalog_rows_tested: u64,
    catalog_rows_matched: u64,
    generic_matches: u64,
    nodes: usize,
    steps: usize,
    sites: usize,
    constraints: usize,
    local_facts: u64,
    applies: u64,
    callee_rows_read: u64,
    callee_rows_inst: u64,
    max_callee_rows: u64,
    max_callee: u32,
    rows: usize,
    frames: usize,
    frame_members: usize,
    derivs_alloc: u64,
    export_copies: u64,
    heap_pushes: u64,
}

/// The functions with the largest solve time per local fact.
fn top_functions_per_fact(sv: &Solver<MinSets>) -> Vec<TopFnPerFact> {
    let prog = sv.prog;
    let mut acc: BTreeMap<u32, FnTotals> = BTreeMap::new();
    for t in &sv.fn_times {
        let a = acc.entry(t.func).or_default();
        a.wall_ns += t.wall_ns;
        a.setup_ns += t.setup_ns;
        a.work_ns += t.work_ns;
        a.export_ns += t.export_ns + t.export_compare_ns;
        a.setup_state_ns += t.setup_state_ns;
        a.setup_nodes_ns += t.setup_nodes_ns;
        a.setup_steps_ns += t.setup_steps_ns;
        a.setup_sites_ns += t.setup_sites_ns;
        a.setup_catalog_ns += t.setup_catalog_ns;
        a.setup_callee_rows_ns += t.setup_callee_rows_ns;
        a.catalog_rows_tested += t.catalog_rows_tested;
        a.catalog_rows_matched += t.catalog_rows_matched;
        a.generic_matches += t.generic_matches;
        a.nodes = a.nodes.max(t.nodes);
        a.steps = a.steps.max(t.steps);
        a.sites = a.sites.max(t.sites);
        a.constraints = a.constraints.max(t.constraints);
        a.local_facts += t.local_facts;
        a.applies += t.applies;
        a.callee_rows_read += t.callee_rows_read;
        a.callee_rows_inst += t.callee_rows_inst;
        if t.max_callee_rows > a.max_callee_rows {
            a.max_callee_rows = t.max_callee_rows;
            a.max_callee = t.max_callee;
        }
        a.rows += t.rows;
        a.frames += t.frames;
        a.frame_members += t.frame_members;
        a.derivs_alloc += t.derivs_alloc;
        a.export_copies += t.export_copies;
        a.heap_pushes += t.heap_pushes;
    }
    let mut perfact: Vec<(u32, f64)> = acc
        .iter()
        .filter(|(_, a)| a.local_facts >= 20)
        .map(|(f, a)| (*f, a.wall_ns as f64 / a.local_facts as f64))
        .collect();
    perfact.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });
    perfact
        .iter()
        .take(10)
        .map(|(f, per)| {
            let a = &acc[f];
            let callee_name = if a.max_callee_rows > 0 {
                prog.callee_name(prog.callee_from_id(a.max_callee))
                    .to_string()
            } else {
                String::new()
            };
            TopFnPerFact {
                function: prog.funcs[*f as usize].name.clone(),
                solve_seconds: a.wall_ns as f64 / 1e9,
                setup_seconds: a.setup_ns as f64 / 1e9,
                work_seconds: a.work_ns as f64 / 1e9,
                export_seconds: a.export_ns as f64 / 1e9,
                setup_state_seconds: a.setup_state_ns as f64 / 1e9,
                setup_nodes_seconds: a.setup_nodes_ns as f64 / 1e9,
                setup_steps_seconds: a.setup_steps_ns as f64 / 1e9,
                setup_sites_seconds: a.setup_sites_ns as f64 / 1e9,
                setup_catalog_seconds: a.setup_catalog_ns as f64 / 1e9,
                setup_callee_rows_seconds: a.setup_callee_rows_ns as f64 / 1e9,
                catalog_rows_tested: a.catalog_rows_tested,
                catalog_rows_matched: a.catalog_rows_matched,
                generic_matches: a.generic_matches,
                nodes: a.nodes as u64,
                steps: a.steps as u64,
                sites: a.sites as u64,
                constraints: a.constraints as u64,
                local_facts: a.local_facts,
                applies: a.applies,
                callee_rows_read: a.callee_rows_read,
                callee_rows_inst: a.callee_rows_inst,
                largest_callee: callee_name,
                largest_callee_rows: a.max_callee_rows,
                rows: a.rows as u64,
                frames: a.frames as u64,
                frame_members: a.frame_members as u64,
                derivations_allocated: a.derivs_alloc,
                derivations_copied: a.export_copies,
                heap_pushes: a.heap_pushes,
                microseconds_per_fact: per / 1e3,
            }
        })
        .collect()
}

fn print_top_functions_per_fact(top: &[TopFnPerFact]) {
    for t in top {
        eprintln!(
            "progress phase=top_functions_per_fact {:.3}ms/fact setup={:.3}s loop={:.3}s export={:.3}s nodes={} steps={} sites={} constraints={} local_facts={} applies={} callee_rows_read={} callee_rows_inst={} largest_callee=\"{}\"({}) rows={} frames={} frame_members={} derivs_alloc={} derivs_copied={} heap_pushes={}",
            t.microseconds_per_fact / 1e3,
            t.setup_seconds,
            t.work_seconds,
            t.export_seconds,
            t.nodes,
            t.steps,
            t.sites,
            t.constraints,
            t.local_facts,
            t.applies,
            t.callee_rows_read,
            t.callee_rows_inst,
            t.largest_callee,
            t.largest_callee_rows,
            t.rows,
            t.frames,
            t.frame_members,
            t.derivations_allocated,
            t.derivations_copied,
            t.heap_pushes,
        );
    }
}

fn sampled_events() -> BTreeMap<String, Sampled> {
    let mut sampled_events = BTreeMap::new();
    for (name, count, ns) in crate::probe::snapshot() {
        let event = crate::probe::NAMES
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, e)| *e);
        let nested = event
            .map(crate::probe::nested_in)
            .unwrap_or("-")
            .to_string();
        sampled_events.insert(
            name.to_string(),
            Sampled {
                count,
                sampled_ns: ns,
                nested_in: nested,
            },
        );
    }
    sampled_events
}

/// The events that the statistics repeat under `solver`.
fn events_of_the_solver(events: &Events) -> Events {
    let mut m = BTreeMap::new();
    for k in [
        "path_cuts",
        "over_guesses",
        "paths_per_node",
        "rows_per_function",
        "widened_by_prefix",
        "widened_to_deep",
        "pair_rows_kept_exact",
        "catalog_matched_generic",
        "findings_widened_only",
        "function_value_depth",
        "weight_truncations",
        "fair_share_calls",
        "fair_share_pairs",
        "fair_share_rows",
        "overflow_dominated",
        "weight_trunc_events",
        "weight_trunc_sets_dropped",
        "weight_trunc_in_max",
        "guess_set_collapsed",
        "scc_round_limit",
        "scc_work_limit",
        "scc_coarse_steps",
        "scc_rounds",
        "scc_max_rounds",
        "scc_components_over_two",
        "scc_widened_pairs",
        "pair_paths_max",
        "pair_paths_p99",
        "openings",
        "openings_reused",
        "opening_depth_max",
        "openings_cut",
        "openings_defaulted",
        "instances_made",
        "nodes_made_by_defaults",
        "open_ports",
        "open_ports_max_per_function",
        "open_ports_cut",
        "nodes_made_by_openings",
        "open_node_guard",
        "functions_resolved_without_openings",
        "functions_defaulted_by_bound",
        "sinks_unsolved_by_bound",
        "const_test_marks",
        "bound_census",
        "fn_value_facts_dropped_at_widen",
        "barrier_unknown_path",
        "findings_via_row_callee_default",
        "findings_via_number_convert",
        "guards_on_non_copy",
        "rows_over_body",
        "iface_default_skipped",
        "barrier_types_unseen",
        "const_test_mark_sites",
        "origin_test_fixes",
        "origin_test_fix_sites",
        "field_rows_matched",
        "field_rows_not_applicable",
        "field_sources_made",
        "field_sink_hits",
        "field_labels_applied",
        "findings_passing",
        "findings_marked",
        "findings_total",
        "findings_plain_behind_typed",
        "findings_plain_behind_typed_sites",
    ] {
        if let Some(v) = events.get(k) {
            m.insert(k.to_string(), *v);
        }
    }
    m
}

fn cut_on_finding(s: &RowLimitCutOnFinding) -> JRowLimitCutOnFinding {
    JRowLimitCutOnFinding {
        function: s.function.clone(),
        fid: s.fid,
        file: s.file.clone(),
        line: s.line,
        node: s.node.clone(),
        pair: s.pair.clone(),
        arms: s.arms.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
        findings: s.findings,
        findings_tier2_only: s.findings_tier2_only,
        first_pair_exact: s.first_pair_exact,
        first_pair_base: s.first_pair_base,
        first_facts: s.first_facts,
        last_pair_exact: s.last_pair_exact,
        last_pair_base: s.last_pair_base,
        last_facts: s.last_facts,
        limit_paths_per_pair: s.limit_paths_per_pair,
        limit_rows_per_function: s.limit_rows_per_function,
        limit_overflow_rows_per_pair: s.limit_overflow_rows_per_pair,
        limit_paths_per_node: s.limit_paths_per_node,
    }
}

/// The 50 port pairs with the most cuts of a row limit.
fn largest_row_limit_cuts(sv: &Solver<MinSets>) -> Vec<JRowLimitCutSite> {
    let mut sites: Vec<_> = sv.stats.row_limit_cut_sites.iter().collect();
    sites.sort_by(|a, b| {
        let ta: u64 = a.1.arms.values().sum();
        let tb: u64 = b.1.arms.values().sum();
        tb.cmp(&ta).then_with(|| a.0.cmp(b.0))
    });
    sites
        .iter()
        .take(50)
        .map(|((fid, ip, op), s)| JRowLimitCutSite {
            function: sv.fname(*fid).to_string(),
            pair: format!("{ip:?} -> {op:?}"),
            arms: s.arms.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
            total: s.arms.values().sum(),
            pair_exact: s.pair_exact,
            pair_base: s.pair_base,
            facts: s.facts,
            limit_paths_per_pair: s.limit_paths_per_pair,
            limit_rows_per_function: s.limit_rows_per_function,
            limit_overflow_rows_per_pair: s.limit_overflow_rows_per_pair,
            limit_paths_per_node: s.limit_paths_per_node,
        })
        .collect()
}

/// The tier 2 findings with a guess at the call of a function value, by the
/// function that calls the value: the ten with the most findings.
fn calls_by_opening_function(prog: &Program, fs: &[Finding]) -> BTreeMap<String, u64> {
    let mut m: BTreeMap<String, u64> = BTreeMap::new();
    for f in fs.iter().filter(|f| f.tier == 2) {
        let mut names: Vec<String> = Vec::new();
        for g in &f.guesses {
            match g {
                Guess::Calls { callee, .. } => {
                    names.push(prog.callee_name(prog.callee_from_id(*callee)).to_string())
                }
                Guess::Many(bits) if crate::algebra::many_names(*bits).contains(&"calls") => {
                    names.push("<collapsed>".to_string())
                }
                _ => {}
            }
        }
        names.sort();
        names.dedup();
        for n in names {
            *m.entry(n).or_default() += 1;
        }
    }
    let mut v: Vec<(String, u64)> = m.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    v.truncate(10);
    v.into_iter().collect()
}

/// The large stores with their elements and bytes.
fn memory_census(run: &Run) -> Vec<crate::solve::MemoryLine> {
    let sv = run.solver;
    let mut census = sv.memory_census(sv.prog, run.findings);
    // The writer streams: one writer form stands at a time, so
    // the census reports the largest single one it held.
    let jb = run.writer_peak as usize;
    if jb > 0 && !run.findings.is_empty() {
        census.push(crate::solve::MemoryLine {
            store: "findings writer form (one at a time)".to_string(),
            elements: 1,
            bytes_each: jb as u64,
            bytes: jb as u64,
        });
    }
    // The text the writer produced: the size of the written
    // findings file, measured at the write — serialising the
    // findings again here would build a second copy of each.
    let tb = run.findings_bytes;
    if tb > 0 && !run.findings.is_empty() {
        census.push(crate::solve::MemoryLine {
            store: "findings JSON text".to_string(),
            elements: run.findings.len() as u64,
            bytes_each: tb / run.findings.len() as u64,
            bytes: tb,
        });
    }
    // The allocator keeps book over every heap allocation and
    // rounds each up to a size class; estimated at 16 bytes over
    // the allocations the census counts.
    let overhead: u64 = census.iter().map(|l| l.elements.saturating_mul(16)).sum();
    if overhead > 0 {
        census.push(crate::solve::MemoryLine {
            store: "allocator overhead (estimated)".to_string(),
            elements: 1,
            bytes_each: overhead,
            bytes: overhead,
        });
    }
    census.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    for l in census.iter().take(5) {
        eprintln!(
            "memory: {:22} {:>10} x {:>6} B = {:>10} MB",
            l.store,
            l.elements,
            l.bytes_each,
            l.bytes >> 20
        );
    }
    census
}
