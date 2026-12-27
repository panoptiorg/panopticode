//! The command line of the engine.
//!
//! ```text
//! flow run --flow-ir DIR... --rules FILE... --out FILE [--stats FILE]
//! flow check-routes --flow-ir DIR... --rules FILE... --findings FILE
//! flow select --in FINDINGS --profile NAME --rules FILE... --out FILE
//! flow expand-findings --in FINDINGS --out FILE
//! ```
//!
//! Each Flow IR directory is one repository: its id is the base name of
//! the dir, or the first line of the `repo-id` file in it. All `--flow-ir`
//! dirs load into one program; the repo id is part of a finding's stable
//! key. The directory holds the value flow, one file per package.

use crate::algebra::*;
use crate::catalog::Catalog;
use crate::check;
use crate::engine;
use crate::ir::{Callee, Program};
use crate::run_stats::{self, mem_check_ns, RunTimes};
use crate::settings::{Settings, Sources};
use crate::solve::{Finding, Hop, HopKind, Progress, Route, Solver};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct JSource {
    pub rule: String,
    pub file: String,
    pub line: u32,
    pub function: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct JSink {
    pub rule: String,
    pub class: String,
    pub file: String,
    pub line: u32,
    pub function: String,
    pub arg: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct JHop {
    pub depth: u32,
    pub kind: String,
    pub function: String,
    pub fid: u32,
    /// The function the hop is in, by the repo-qualified iid the loader
    /// keys (`repo`, U+0001, the iid the frontend wrote). Empty on a hop
    /// read from a file of the writer before this field: those name the
    /// function by `fid`.
    #[serde(default)]
    pub iid: String,
    pub file: String,
    pub line: u32,
    pub text: String,
    pub step: Option<u32>,
    pub site: Option<u32>,
    /// The callee as a number (functions first, then externs): only files
    /// of the writer before the stable form carry it.
    pub callee: Option<u32>,
    /// The callee by name: the function's repo-qualified iid when the
    /// callee is a function of the program, else the name of the extern.
    #[serde(default)]
    pub callee_name: Option<String>,
    pub input: String,
    pub output: String,
    #[serde(default)]
    pub path: String,
    pub rule_kind: String,
    pub rule_index: u32,
    pub arg: u32,
    pub result: u32,
}

/// One alternative route of a finding: a second way to reach the same sink
/// from the same source (the same stable key), kept beside the primary.
/// Every field that varies per route stands here, so nothing of the route
/// is lost.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct JAlt {
    pub tier: u8,
    pub route: Vec<JHop>,
    pub guesses: Vec<String>,
    pub guess_callees: Vec<String>,
    pub guess_sets: Vec<Vec<String>>,
    pub guess_sets_truncated: bool,
    pub guess_set_callees: Vec<Vec<String>>,
    #[serde(default)]
    pub reached_from_entry: bool,
    #[serde(default)]
    pub plain: bool,
    #[serde(default)]
    pub value_types: Vec<String>,
    #[serde(default)]
    pub position_ok: bool,
    #[serde(default)]
    pub origin_fixed: bool,
    /// The route's sink sits at a closed call site with no targets: the
    /// call cannot run.
    #[serde(default)]
    pub unreachable_call: bool,
    #[serde(default)]
    pub widened_only: bool,
    /// The sorted route-mark names of this route (`remote_result`,
    /// `callback_result`), empty when none.
    #[serde(default)]
    pub route_marks: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct JFinding {
    pub source: JSource,
    pub sink: JSink,
    pub kinds: Vec<String>,
    /// The function where the source row and the sink row meet: the function
    /// of the depth-0 hops of the route. It is the request handler only when
    /// the source is read in the handler; a source that the code reads deeper
    /// in the call graph meets the sink in the function that holds that read.
    pub meet_function: String,
    pub tier: u8,
    /// The guesses of the cheapest set, as text.
    pub guesses: Vec<String>,
    /// The callees that the guesses name.
    pub guess_callees: Vec<String>,
    /// Each minimal guess set of the finding, as text. A finding stands
    /// without a guess `g` when one of its sets has no `g`.
    pub guess_sets: Vec<Vec<String>>,
    /// The weight dropped sets: `guess_sets` may lack some.
    pub guess_sets_truncated: bool,
    /// OUTPUT ONLY, no effect on the finding: a call reaches the function
    /// of the source from an entry of the program (a function with an
    /// endpoint, or a function nothing calls). The call graph misses
    /// callers behind guessed dispatch, so `false` is a question for a
    /// human, not a drop.
    #[serde(default)]
    pub reached_from_entry: bool,
    /// The marks of the finding (the label cut is a view, not a
    /// deletion): `plain` = some route carries no barrier type;
    /// `value_types` = the barrier names of the typed routes, each only
    /// when it is in the class's barrier list; `position_ok` = some route
    /// has a position the class requires; `origin_fixed` = some route
    /// passed a passing origin test. A finding passes its class when
    /// `plain` (or the class has no barrier list) AND `position_ok`.
    #[serde(default)]
    pub plain: bool,
    #[serde(default)]
    pub value_types: Vec<String>,
    #[serde(default)]
    pub position_ok: bool,
    #[serde(default)]
    pub origin_fixed: bool,
    /// The finding's sink (or a call its route flows through) sits at a
    /// closed call site with no targets: the call cannot run. The default
    /// profile drops such a finding; `all` keeps it.
    #[serde(default)]
    pub unreachable_call: bool,
    /// The sorted route-mark names the record's primary route carries
    /// (`remote_result`, `callback_result`), empty when none. A mark name
    /// is not a type label: `value_types` holds type labels only. A
    /// record leaves a profile only when EVERY route carries the mark.
    #[serde(default)]
    pub route_marks: Vec<String>,
    /// The callees that each set of `guess_sets` names, set by set.
    pub guess_set_callees: Vec<Vec<String>>,
    /// Every sink callee the finding stands for: the sink rows of one
    /// call site, argument and class are one finding (the interface
    /// method's row and the rows of the dispatch candidates), and this
    /// lists the callee of each of its sink rows.
    #[serde(default)]
    pub sink_callees: Vec<String>,
    /// Every route of this finding uses a widened fact (a limit cut a path).
    /// A profile may drop such findings; `default` drops them (a widened
    /// route carries a guess, so it is tier 2: the finding goes to
    /// `guessed`).
    #[serde(default)]
    pub widened_only: bool,
    /// The index of the finding that covers this one: the cover's route
    /// passes this finding's source site and both meet at the same sink.
    /// Set only in the `all` profile.
    #[serde(default)]
    pub covered_by: Option<u32>,
    /// The indices of the findings this finding covers (their source sites
    /// its route passes, same sink). Set only in the `all` profile.
    #[serde(default)]
    pub also_sources: Vec<u32>,
    pub route: Vec<JHop>,
    /// The repository the finding was loaded from: the repo id of the
    /// `--flow-ir` dir that holds the meet function (the repo of the
    /// finding's owner). Empty on a finding read from a file that the
    /// writer wrote before this field existed.
    #[serde(default)]
    pub repo: String,
    /// The key of the finding: stable across runs. It names no run-local
    /// index (no function number, no site number, no string-table index);
    /// two runs over the same inputs give the same keys, and two findings
    /// of different repos never share one. 12 fields joined with `|`, in
    /// this order: repo, source rule, source file, source line, source
    /// function, source parameter, sink rule, sink class, sink file, sink
    /// line, sink function, sink argument. (Catalog labels and code
    /// symbols carry no `|`.) The route names its functions, fields and
    /// map keys by name, so the whole record is run-stable.
    #[serde(default)]
    pub key: String,
    /// The other routes of the finding: records that share the stable key
    /// but were reached by a different route (a guess route, a widened
    /// route). The primary is the best route; a profile that passes the
    /// record on any route may re-pick the primary among the routes that
    /// pass. Empty when the finding has one route.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alternatives: Vec<JAlt>,
}

/// Does the call have the contract of another service or of a topic in its name?
fn has_contract(prog: &Program, gid: u32) -> bool {
    if prog.step_of_gid(gid).is_some() {
        return false;
    }
    let (fi, si) = prog.site_of_gid(gid);
    let site = &prog.funcs[fi as usize].sites[si as usize];
    let mut names = site.candidates.iter().map(|c| prog.callee_name(c.callee));
    names.any(|name| crate::contract::split(name).1.is_some())
}

fn site_pos(prog: &Program, gid: u32) -> (String, u32, String) {
    // a step gid: the position of a field (property) source or sink is
    // the LOAD/STORE step's own line, with the node's line as the fallback
    if let Some((fi, si)) = prog.step_of_gid(gid) {
        let f = &prog.funcs[fi as usize];
        let st = &f.flow.steps[si as usize];
        let at = |n: u32| f.flow.nodes.get(n as usize).map_or(0, |x| x.line);
        let line = if st.line != 0 {
            st.line
        } else {
            at(st.to).max(at(st.from))
        };
        return (f.file.clone(), line, f.name.clone());
    }
    let (fi, si) = prog.site_of_gid(gid);
    let f = &prog.funcs[fi as usize];
    (
        f.file.clone(),
        f.flow.sites[si as usize].line,
        f.name.clone(),
    )
}

/// What each request handler gives back: one line for each row of its summary that goes from the request
/// to a result, or into the messages that it sends. A client in another service can use these rows in place of a
/// guess about the answer.
fn write_answers<W: Weight>(prog: &Program, sv: &Solver<W>, file: &str) -> Result<usize, String> {
    let mut out = String::new();
    let mut n = 0;
    for (i, f) in prog.funcs.iter().enumerate() {
        let Some(s) = &sv.summaries[i] else { continue };
        for e in f.endpoints.iter().filter(|e| e.says_answer()) {
            // a handler without a row is also an answer: nothing of the request comes back
            out.push_str(
                &serde_json::json!({"contract": e.contract, "function": f.name}).to_string(),
            );
            out.push('\n');
            for r in &s.rows {
                let Port::Param(p) = r.in_port else { continue };
                if !e.params.contains(&p) {
                    continue;
                }
                // with the places of the parts, the reader needs the path from the parameter on
                let input = match e.is_placed() {
                    true => Some(r.in_path),
                    false => {
                        let parts = e.requests_in(p);
                        parts.iter().find_map(|x| below(&r.in_path, x, r.keeps))
                    }
                };
                let Some(input) = input else {
                    continue;
                };
                let (result, output) = match (r.out_port, &e.answer) {
                    (Port::Return(j), None) => (j, r.out_path),
                    (Port::ArgOut(q), Some(sent)) if !sent.in_result && q == sent.param => {
                        match below(&r.out_path, &sent.path, r.keeps) {
                            Some(output) => (0, output),
                            None => continue,
                        }
                    }
                    (Port::Return(0), Some(sent)) if sent.in_result => {
                        match below(&r.out_path, &sent.path, r.keeps) {
                            Some(output) => (0, output),
                            None => continue,
                        }
                    }
                    _ => continue,
                };
                let Some(g) = r.groups.iter().min_by(|x, y| x.w.cost_cmp(&y.w)) else {
                    continue;
                };
                let guesses: Vec<String> =
                    g.w.cheapest()
                        .iter()
                        .map(|x| guess_text(prog, x).0)
                        .collect();
                let line = serde_json::json!({
                    "contract": e.contract,
                    "function": f.name,
                    "param": p,
                    "in": crate::solve::path_token(prog, &input),
                    "result": result,
                    "out": crate::solve::path_token(prog, &output),
                    "keeps": r.keeps,
                    "guesses": guesses,
                    "types": if r.labels.ty_clear { (*r.labels.ty_add).clone() } else { Default::default() },
                });
                out.push_str(&line.to_string());
                out.push('\n');
                n += 1;
            }
        }
    }
    std::fs::write(file, out).map_err(|e| format!("{file}: {e}"))?;
    Ok(n)
}

/// The rest of the path below `part`. A path that ends above `part` holds it only with all that is below the path
/// (`keeps`, or an open end). `None`: the path does not lead there.
fn below(path: &Path, part: &[Content], keeps: bool) -> Option<Path> {
    let items = path.items();
    if !items.iter().zip(part).all(|(a, b)| a.matches(*b)) {
        return None;
    }
    match items.get(part.len()..) {
        Some(rest) => Some(Path::from_items(rest, path.rest()).0),
        None if path.rest() => Some(Path::DEEP),
        None => keeps.then_some(Path::EMPTY),
    }
}

fn guess_text(prog: &Program, g: &Guess) -> (String, Option<String>) {
    match g {
        Guess::Leaf { callee, i, j } => {
            let n = prog.callee_name(prog.callee_from_id(*callee)).to_string();
            (
                format!("assumed: {n} argument {i} reaches result {j}"),
                Some(n),
            )
        }
        Guess::LeafOut {
            callee,
            arg,
            target,
        } => {
            let n = prog.callee_name(prog.callee_from_id(*callee)).to_string();
            (
                format!("leaf_out: {n} argument {arg} is written into the argument at position {target}"),
                Some(n),
            )
        }
        Guess::Disp { site, target } => {
            let (file, line, func) = site_pos(prog, *site);
            let n = prog.callee_name(prog.callee_from_id(*target)).to_string();
            (
                format!("dispatch: {func} ({file}:{line}) may call {n}"),
                Some(n),
            )
        }
        Guess::Type { ty, .. } => {
            let t = &prog.types[*ty as usize];
            (format!("dispatch: the object is a {t}, one of several types"), None)
        }
        Guess::Types => (
            format!("dispatch: more than {NOTES_BOUND} objects of the way are one of several types, and they may not belong together"),
            None,
        ),
        Guess::Widened => ("widened: a limit cut a path".to_string(), None),
        Guess::Untyped(c) => {
            let n = prog.callee_name(prog.callee_from_id(*c)).to_string();
            (format!("untyped: {n} has no types"), Some(n))
        }
        Guess::Calls { callee, arg } => {
            let n = prog.callee_name(prog.callee_from_id(*callee)).to_string();
            (
                format!("calls: {n} may call the function value at argument {arg}"),
                Some(n),
            )
        }
        Guess::SolveBound(callee) => {
            let n = prog.callee_name(prog.callee_from_id(*callee)).to_string();
            (
                format!("solve-bound: the facts of {n} crossed the solve bound, the function is defaulted"),
                Some(n),
            )
        }
        Guess::Many(_) => (
            format!("many: more than {MANY_GUESS_BOUND} assumptions"),
            None,
        ),
        Guess::RemoteResult { callee, i, .. } => {
            let n = prog.callee_name(prog.callee_from_id(*callee)).to_string();
            (
                format!("remote: the result of {n} can hold argument {i}, another service or a library makes it"),
                Some(n),
            )
        }
        Guess::Object { func, step } => {
            let f = &prog.funcs[*func as usize];
            let st = &f.flow.steps[*step as usize];
            (
                format!(
                    "object: a place of {} holds several objects in turn, the write can go into n{} (line {})",
                    f.name, st.from, f.flow.nodes[st.from as usize].line
                ),
                Some(f.name.clone()),
            )
        }
        Guess::ObjectOfCall { site } => {
            let (f, si) = prog.site_of_gid(*site);
            let f = &prog.funcs[f as usize];
            (
                format!(
                    "object: a call in {} fills a place that holds several objects in turn (line {})",
                    f.name, f.flow.sites[si as usize].line
                ),
                Some(f.name.clone()),
            )
        }
        Guess::OneOf { func } => {
            let n = prog.funcs[*func as usize].name.clone();
            (format!("one-of: the variable or field holds one of several functions, {n} is one of them"), Some(n))
        }
        Guess::SameCallback { func } => {
            let n = prog.funcs[*func as usize].name.clone();
            (format!("same-callback: {n} calls one function value at several places, a result can hold the data of another call"), Some(n))
        }
        Guess::CallbackResult { callee } => {
            let n = prog.callee_name(prog.callee_from_id(*callee)).to_string();
            (
                format!(
                    "callback: the result of {n} is assumed to carry what its function argument holds"
                ),
                Some(n),
            )
        }
    }
}

/// The texts of the guesses of one set. A collapsed set says `many` and, for
/// every kind of guess that it replaced, one entry named by that kind, so a
/// set that holds `many` still answers which guesses it may hold.
fn set_texts(prog: &Program, set: &[Guess]) -> Vec<String> {
    let mut out = Vec::new();
    for g in set {
        if let Guess::Many(bits) = g {
            out.push(format!("many: more than {MANY_GUESS_BOUND} assumptions"));
            for name in many_names(*bits) {
                out.push(format!("{name}: many (over the guess bound)"));
            }
        } else {
            out.push(guess_text(prog, g).0);
        }
    }
    out
}

fn hop_json(prog: &Program, h: &Hop) -> JHop {
    let (mut file, mut line) = (String::new(), 0);
    if h.fid != u32::MAX {
        let f = &prog.funcs[h.fid as usize];
        file = f.file.clone();
        match h.kind {
            HopKind::Step => {
                if let Some(s) = h.step {
                    line = f.flow.nodes[f.flow.steps[s as usize].to as usize].line;
                }
            }
            HopKind::WriteBack => {
                if let Some(s) = h.step {
                    line = f.flow.nodes[f.flow.steps[s as usize].from as usize].line;
                } else if let Some(s) = h.site {
                    line = f.flow.sites.get(s as usize).map_or(0, |x| x.line);
                }
            }
            // a remote default hop carries the site, as a call hop does; a
            // plain default has neither site nor step, so the arm is a
            // no-op for it
            HopKind::Call | HopKind::Model | HopKind::Dynamic | HopKind::Default => {
                if let Some(s) = h.site {
                    line = f.flow.sites.get(s as usize).map_or(0, |x| x.line);
                } else if let Some(s) = h.step {
                    // a field (property) hop: the step's own line, with the
                    // node's line as the fallback
                    let st = &f.flow.steps[s as usize];
                    let at = |n: u32| f.flow.nodes.get(n as usize).map_or(0, |x| x.line);
                    line = if st.line != 0 {
                        st.line
                    } else {
                        at(st.to).max(at(st.from))
                    };
                }
            }
            _ => {}
        }
    }
    let kind = match h.kind {
        HopKind::Seed => "seed",
        HopKind::Step => "step",
        HopKind::Call => "call",
        HopKind::Model => "model",
        HopKind::Default => "default",
        HopKind::Dynamic => "dynamic",
        HopKind::Cut => "cut",
        HopKind::Link => "link",
        HopKind::WriteBack => "writeback",
    };
    JHop {
        depth: h.depth,
        kind: kind.into(),
        function: h.func.to_string(),
        // the run-local function index does not go out: the hop names its
        // function by the repo-qualified iid (empty only on a hop that is
        // in no function of the program, which no written hop is)
        fid: 0,
        iid: if h.fid != u32::MAX {
            prog.funcs[h.fid as usize].iid.clone()
        } else {
            String::new()
        },
        file,
        line,
        text: h.text.to_string(),
        step: h.step,
        site: h.site,
        // the run-local callee number does not go out: the hop names the
        // callee by name (the function's repo-qualified iid, or the
        // extern's name; the bare function name only when the iid is
        // empty, which no loaded function is)
        callee: None,
        callee_name: h.callee.map(|c| match prog.callee_from_id(c) {
            crate::ir::Callee::Func(g) => {
                let f = &prog.funcs[g as usize];
                if f.iid.is_empty() {
                    f.name.clone()
                } else {
                    f.iid.clone()
                }
            }
            crate::ir::Callee::Extern(i) => prog.externs[i as usize].clone(),
        }),
        input: h.input.to_string(),
        output: h.output.to_string(),
        path: h.path.to_string(),
        rule_kind: h.rule.as_ref().map(|r| r.0.to_string()).unwrap_or_default(),
        rule_index: h.rule.as_ref().map(|r| r.1).unwrap_or(0),
        arg: h.arg_res.map(|a| a.0).unwrap_or(0),
        result: h.arg_res.map(|a| a.1).unwrap_or(0),
    }
}

/// The writer form of one finding: converted when the output needs it, so
/// the findings of a run never all stand in memory at once.
/// The `route_marks` of a record: the sorted route-mark names the flags
/// hold for. A mark name is not a type label; `value_types` holds type
/// labels only.
fn route_marks_of(remote_result: bool, callback_result: bool) -> Vec<String> {
    let mut marks = Vec::new();
    if remote_result {
        marks.push("remote_result".to_string());
    }
    if callback_result {
        marks.push("callback_result".to_string());
    }
    marks.sort();
    marks
}

pub(crate) fn finding_json(prog: &Program, cat: &Catalog, f: &Finding) -> JFinding {
    let mut j = finding_without_hops(prog, cat, f);
    let hops = |route: &Route| route.iter().map(|h| hop_json(prog, h)).collect();
    j.route = hops(&f.route);
    for (to, from) in j.alternatives.iter_mut().zip(&f.alternatives) {
        to.route = hops(&from.route);
    }
    j
}

/// The writer form of a finding with empty routes. The routes of the
/// findings share their hops, so a writer can give each hop out once.
fn finding_without_hops(prog: &Program, cat: &Catalog, f: &Finding) -> JFinding {
    let endpoint = cat.sources[f.source_rule as usize].endpoint.is_some();
    let (sfile, sline, sfn) = if endpoint {
        let g = &prog.funcs[f.source_site as usize];
        (g.file.clone(), g.line, g.name.clone())
    } else {
        site_pos(prog, f.source_site)
    };
    let (kfile, kline, kfn) = site_pos(prog, f.sink_site);
    let mut texts = Vec::new();
    let mut callees = Vec::new();
    for g in &f.guesses {
        let (t, c) = guess_text(prog, g);
        texts.push(t);
        if let Some(c) = c {
            if !callees.contains(&c) {
                callees.push(c);
            }
        }
    }
    let kinds: Vec<String> = cat
        .kinds
        .iter()
        .enumerate()
        .filter(|(i, _)| f.kinds & (1 << i) != 0)
        .map(|(_, k)| k.clone())
        .collect();
    // a field (property) sink reports its `<Type>#<prop>`, not the empty
    // callee
    let sink_rule = match &cat.sinks[f.sink_rule as usize].field {
        Some(fl) => fl.spec.clone(),
        None => crate::like::row_name(prog, &cat.sinks[f.sink_rule as usize].callee, f.sink_site)
            .to_string(),
    };
    let mut part = crate::ports::path_of(f.source_param);
    let source_rule = &cat.sources[f.source_rule as usize];
    if crate::ports::on() && endpoint {
        let param = crate::ports::param_of(f.source_param);
        let entries = &prog.funcs[f.source_site as usize].endpoints;
        let of_rule = |e: &&crate::ir::EndpointInfo| Some(&e.kind) == source_rule.endpoint.as_ref();
        if entries.iter().filter(of_rule).any(|e| e.is_placed()) {
            // two parameters can be two parts of the request
            let below = if part.is_empty() { "" } else { "." };
            part = format!("p{param}{below}{part}");
        }
    }
    if !endpoint && has_contract(prog, f.source_site) {
        // the rows of one function can stand for more than one part of a message
        let above = crate::solve::path_token(prog, &source_rule.out.path);
        let is_split = !above.is_empty() && !part.is_empty();
        part = format!("{above}{}{part}", if is_split { "." } else { "" });
    }
    let source = JSource {
        rule: match part.is_empty() {
            true => source_rule.label(),
            false => format!("{} @ {part}", source_rule.label()),
        },
        file: sfile,
        line: sline,
        function: sfn,
    };
    let sink = JSink {
        rule: sink_rule,
        class: f.sink_class.clone(),
        file: kfile,
        line: kline,
        function: kfn,
        arg: f.sink_arg,
    };
    let repo = prog
        .repo_name(prog.funcs[f.owner as usize].repo)
        .to_string();
    let key = finding_key(&repo, &source, &sink, f.source_param);
    JFinding {
        source,
        sink,
        kinds,
        meet_function: prog.funcs[f.owner as usize].name.clone(),
        tier: f.tier,
        guesses: texts,
        guess_callees: callees,
        guess_sets: f
            .guess_sets
            .iter()
            .map(|set| set_texts(prog, set))
            .collect(),
        guess_sets_truncated: f.guess_sets_truncated,
        reached_from_entry: f.reached_from_entry,
        plain: f.plain,
        value_types: f.value_types.clone(),
        position_ok: f.position_ok,
        origin_fixed: f.origin_fixed,
        unreachable_call: f.unreachable_call,
        route_marks: route_marks_of(f.remote_result, f.callback_result),
        guess_set_callees: f
            .guess_sets
            .iter()
            .map(|set| {
                let mut names: Vec<String> = Vec::new();
                for g in set {
                    if let Some(n) = guess_text(prog, g).1 {
                        if !names.contains(&n) {
                            names.push(n);
                        }
                    }
                }
                names
            })
            .collect(),
        sink_callees: f.sink_callees.clone(),
        widened_only: f.widened_only,
        covered_by: f.covered_by,
        also_sources: f.also_sources.clone(),
        route: Vec::new(),
        repo,
        key,
        alternatives: f
            .alternatives
            .iter()
            .map(|a| JAlt {
                tier: a.tier,
                route: Vec::new(),
                guesses: a.guesses.iter().map(|g| guess_text(prog, g).0).collect(),
                guess_callees: {
                    let mut names: Vec<String> = Vec::new();
                    for g in &a.guesses {
                        if let Some(n) = guess_text(prog, g).1 {
                            if !names.contains(&n) {
                                names.push(n);
                            }
                        }
                    }
                    names
                },
                guess_sets: a
                    .guess_sets
                    .iter()
                    .map(|set| set_texts(prog, set))
                    .collect(),
                guess_sets_truncated: a.guess_sets_truncated,
                guess_set_callees: a
                    .guess_sets
                    .iter()
                    .map(|set| {
                        let mut names: Vec<String> = Vec::new();
                        for g in set {
                            if let Some(n) = guess_text(prog, g).1 {
                                if !names.contains(&n) {
                                    names.push(n);
                                }
                            }
                        }
                        names
                    })
                    .collect(),
                reached_from_entry: a.reached_from_entry,
                plain: a.plain,
                value_types: a.value_types.clone(),
                position_ok: a.position_ok,
                origin_fixed: a.origin_fixed,
                unreachable_call: a.unreachable_call,
                widened_only: a.widened_only,
                route_marks: route_marks_of(a.remote_result, a.callback_result),
            })
            .collect(),
    }
}

/// The run-stable key of a finding (the `key` field of `JFinding`): the
/// repo id plus the names and positions of the source and the sink, no
/// run-local index.
pub fn finding_key(repo: &str, s: &JSource, k: &JSink, source_param: u32) -> String {
    format!(
        "{repo}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        s.rule,
        s.file,
        s.line,
        s.function,
        source_param,
        k.rule,
        k.class,
        k.file,
        k.line,
        k.function,
        k.arg
    )
}

pub fn findings_json(prog: &Program, cat: &Catalog, fs: &[Finding]) -> Vec<JFinding> {
    fs.iter().map(|f| finding_json(prog, cat, f)).collect()
}

/// Does the finding pass its sink class? `plain` (or the class has no
/// barrier list) AND the position the class requires is possible on some
/// route.
pub fn finding_passes(cat: &Catalog, f: &JFinding) -> bool {
    let ci = cat.classes.iter().position(|c| c == &f.sink.class);
    let barrier_empty = ci.is_none_or(|i| cat.class_barriers[i].is_empty());
    let req = ci.map_or(0, |i| cat.class_requires_position[i]);
    (f.plain || barrier_empty) && (req == 0 || f.position_ok)
}

/// Does the profile keep the finding? A profile is a VIEW over the
/// findings: the tool keeps every finding, the profile picks.
/// - `default`: keep a finding that passes its class AND has a route that
///   passes with no guess (tier 1): the report shows what is proved, the
///   guessed flows go to `guessed`;
/// - `guessed`: keep a finding that passes its class whose every
///   class-passing route carries a guess (tier 2). A finding that also has
///   a guess-free passing route stays in `default`, so the two views
///   have no finding in common;
/// - `all`: keep every finding;
/// - a catalog profile `[[profile]] name, keep_typed = [classes]`: also
///   keep the marked findings of the named classes. A finding covered by
///   another (its source site the cover's route passes, same sink) is a
///   second row of one flow: every profile but `all` keeps the cover only.
///   A profile with `drop_widened_only = true` also drops the findings
///   whose every route uses a widened fact. A profile with `max_tier = n`
///   keeps the findings of tier n and below only (`proved` = 1: the
///   findings whose route carries no guess).
///
/// A finding carries its alternative routes: it passes when ANY of its
/// routes passes (the tier of the best route, one route not widened, one
/// route that passes the class).
pub fn profile_keeps(cat: &Catalog, f: &JFinding, name: &str) -> bool {
    if name == "all" {
        return true;
    }
    if f.covered_by.is_some() {
        return false;
    }
    let p = cat.profiles.iter().find(|p| p.name == name);
    let keep_typed: &[String] = if name == "default" || name == "guessed" {
        &[]
    } else {
        p.map(|p| &p.keep_typed[..]).unwrap_or(&[])
    };
    let (drop_widened, max_tier) = match name {
        // The tier cut of the built-in views: `default` keeps the routes
        // without a guess, `guessed` is set below (it needs the whole
        // route list, not a per-route bound).
        "default" => (false, Some(1u8)),
        "guessed" => {
            // A guess-free route that passes the class puts the finding in
            // `default`, not here.
            if routes_pass(cat, f, false, Some(1)) {
                return false;
            }
            return routes_pass(cat, f, false, None);
        }
        _ => (
            p.is_some_and(|p| p.drop_widened_only),
            p.and_then(|p| p.max_tier),
        ),
    };
    routes_pass(cat, f, drop_widened, max_tier) || keep_typed.iter().any(|c| c == &f.sink.class)
}

/// Does some route of the finding pass its sink class under the view's
/// bounds? `plain` (or the class has no barrier list) AND the position the
/// class requires is possible on that route. A route whose
/// `unreachable_call` mark is set runs at a closed call site with no
/// targets: the call cannot run, and no view but `all` keeps a finding
/// whose routes all carry it. A route that carries a route mark
/// (`remote_result`, `callback_result`) shows a flow that rests on one
/// guess about what another part of the program does, so a marked route
/// never carries a view (the any-route-passes rule: one clean route keeps
/// the record).
fn routes_pass(cat: &Catalog, f: &JFinding, drop_widened: bool, max_tier: Option<u8>) -> bool {
    let routes = std::iter::once((
        f.tier,
        f.widened_only,
        f.plain,
        f.position_ok,
        f.unreachable_call,
        !f.route_marks.is_empty(),
    ))
    .chain(f.alternatives.iter().map(|a| {
        (
            a.tier,
            a.widened_only,
            a.plain,
            a.position_ok,
            a.unreachable_call,
            !a.route_marks.is_empty(),
        )
    }));
    for (tier, widened, plain, position_ok, unreachable, marked) in routes {
        if drop_widened && widened {
            continue;
        }
        if unreachable {
            continue;
        }
        if marked {
            continue;
        }
        if let Some(max) = max_tier {
            if tier > max {
                continue;
            }
        }
        let ci = cat.classes.iter().position(|c| c == &f.sink.class);
        let barrier_empty = ci.is_none_or(|i| cat.class_barriers[i].is_empty());
        let req = ci.map_or(0, |i| cat.class_requires_position[i]);
        if (plain || barrier_empty) && (req == 0 || position_ok) {
            return true;
        }
    }
    false
}

/// `select --in FINDINGS --profile NAME --catalog FILE --out FILE`: write
/// the findings the profile keeps. The output is the input file with the
/// findings the profile drops removed — the same tables, format and key
/// order as the writer, so check-routes reads both the same way.
fn cmd_select(args: &[String]) -> Result<i32, String> {
    let a = Args::parse(args, &["in", "out", "profile", "rules", "flow-ir"])?;
    let profile = a.need("profile")?;
    let path = a.need("in")?;
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    // the class definitions and the profiles live in the catalog(s); the
    // flow IR is not needed for the view, so the catalogs parse alone
    let mut prog = Program::new();
    a.need("rules")?;
    let cat = engine::load_rules(&a.rules, &mut prog)?;
    let (fs, _) = parse_findings_v2(&text)?;
    let kept = fs
        .iter()
        .filter(|f| profile_keeps(&cat, f, profile))
        .count();
    let out = a.need("out")?;
    let text = select_json(&text, &cat, profile)?;
    std::fs::write(out, text).map_err(|e| format!("{out}: {e}"))?;
    println!(
        "selected {kept} of {} findings (profile {profile}) to {out}",
        fs.len()
    );
    Ok(0)
}

// ---- the findings file, version 2: compact, with string and hop tables ----
//
// The file is one JSON object:
//   {"format": "flow-findings", "version": 2,
//    "files": [...], "functions": [...], "strings": [...],
//    "hop_fields": [...], "hops": [[...], ...],
//    "finding_fields": [...], "source_fields": [...], "sink_fields": [...],
//    "findings": [[...], ...]}
// `files` and `functions` hold each distinct file and function name once;
// every field named `file` or `function` (and `meet_function`) is an index
// into them. `strings` holds each other distinct string once (rule names,
// classes, kinds, port names, guess texts and callee names, and the route
// hop `text`s); every other string field is an index into it.
//
// The findings of one run share most of their route hops, so each distinct
// hop record stands once in the `hops` table and a finding's `route` is a
// list of indices into it. The records of the `hops` table and of the
// `findings` array (with their `source` and `sink`) are positional arrays;
// `hop_fields`, `finding_fields`, `source_fields` and `sink_fields` name
// the fields in order, once at the top, so no key is written per record.
// The findings keep the order and all field values of the version 1 array;
// `expand-findings` writes that array back.

/// The format and version the findings file carries. Version 3: a hop
/// names its function by the repo-qualified iid and its callee by name,
/// the access paths name fields and map keys (one escaping rule), and a
/// finding carries its alternative routes. Version 2 files (the numeric
/// hop form) still read.
pub const FINDINGS_FORMAT: &str = "flow-findings";
pub const FINDINGS_VERSION: u32 = 3;

/// The field names of one record of the `hops` table, in order. Position 3
/// (`iid`) is an index into the `strings` table (the repo-qualified iid of
/// the function the hop is in); position 9 (`callee`) an index into the
/// `strings` table (the callee's iid, or the extern's name), absent on the
/// hops that name no callee.
pub const HOP_FIELDS: [&str; 17] = [
    "depth",
    "kind",
    "function",
    "iid",
    "file",
    "line",
    "text",
    "step",
    "site",
    "callee",
    "input",
    "output",
    "path",
    "rule_kind",
    "rule_index",
    "arg",
    "result",
];

/// The hop fields of a version 2 file: position 3 is the function's
/// program index, position 9 the callee's number (functions first, then
/// externs).
pub const HOP_FIELDS_V2: [&str; 17] = [
    "depth",
    "kind",
    "function",
    "fid",
    "file",
    "line",
    "text",
    "step",
    "site",
    "callee",
    "input",
    "output",
    "path",
    "rule_kind",
    "rule_index",
    "arg",
    "result",
];

/// The field names of one record of the `alts` table, in order: one
/// alternative route of a finding.
pub const ALT_FIELDS: [&str; 15] = [
    "tier",
    "route",
    "guesses",
    "guess_callees",
    "guess_sets",
    "guess_sets_truncated",
    "guess_set_callees",
    "reached_from_entry",
    "plain",
    "value_types",
    "position_ok",
    "origin_fixed",
    "widened_only",
    "unreachable_call",
    "route_marks",
];

/// The field names of one finding of the `findings` array, in order.
pub const FINDING_FIELDS: [&str; 25] = [
    "source",
    "sink",
    "kinds",
    "meet_function",
    "tier",
    "guesses",
    "guess_callees",
    "guess_sets",
    "guess_sets_truncated",
    "reached_from_entry",
    "guess_set_callees",
    "route",
    "plain",
    "value_types",
    "position_ok",
    "origin_fixed",
    "widened_only",
    "covered_by",
    "also_sources",
    "sink_callees",
    "repo",
    "key",
    "alternatives",
    "unreachable_call",
    "route_marks",
];

/// The finding fields of the first format, without the label marks. A reader
/// accepts the legacy header: every finding of an old file passed its
/// class (the walk cut the rest), so the marks default to passing.
pub const FINDING_FIELDS_LEGACY: [&str; 12] = [
    "source",
    "sink",
    "kinds",
    "meet_function",
    "tier",
    "guesses",
    "guess_callees",
    "guess_sets",
    "guess_sets_truncated",
    "reached_from_entry",
    "guess_set_callees",
    "route",
];

/// The field names of a finding's `source`, in order.
pub const SOURCE_FIELDS: [&str; 4] = ["rule", "file", "line", "function"];

/// The field names of a finding's `sink`, in order.
pub const SINK_FIELDS: [&str; 6] = ["rule", "class", "file", "line", "function", "arg"];

/// One string table: each distinct string once, indexed in first-use
/// order. The lookup map lives next to the items so the streaming writer
/// can resolve indices; the map's keys duplicate the table strings, which
/// the memory census counts as part of the tables.
struct StringTable {
    map: std::collections::HashMap<String, u32>,
    items: Vec<String>,
}

impl StringTable {
    fn new() -> Self {
        StringTable {
            map: std::collections::HashMap::new(),
            items: Vec::new(),
        }
    }
    fn idx(&mut self, s: &str) -> u32 {
        if let Some(i) = self.map.get(s) {
            return *i;
        }
        let i = self.items.len() as u32;
        self.items.push(s.to_string());
        self.map.insert(s.to_string(), i);
        i
    }
}

/// One hop record: each distinct hop of all routes once, its fields in the
/// order of `HOP_FIELDS`. A tuple serialises as a JSON array. The string
/// fields hold indices into the `strings`, `files` and `functions` tables
/// (positions 1, 2, 4, 6, 10, 11, 12, 13); the rest are the values of the
/// version 1 hop.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Hash)]
pub struct HopRec(
    pub u32,
    pub u32,
    pub u32,
    pub u32,
    pub u32,
    pub u32,
    pub u32,
    pub Option<u32>,
    pub Option<u32>,
    pub Option<u32>,
    pub u32,
    pub u32,
    pub u32,
    pub u32,
    pub u32,
    pub u32,
    pub u32,
);

/// The `hops` table: each distinct hop record once, indexed in first-use
/// order, with its lookup map (as `StringTable`).
struct HopTable {
    map: std::collections::HashMap<HopRec, u32>,
    items: Vec<HopRec>,
}

impl HopTable {
    fn new() -> Self {
        HopTable {
            map: std::collections::HashMap::new(),
            items: Vec::new(),
        }
    }
    fn idx(&mut self, r: HopRec) -> u32 {
        if let Some(i) = self.map.get(&r) {
            return *i;
        }
        let i = self.items.len() as u32;
        self.items.push(r.clone());
        self.map.insert(r, i);
        i
    }
}

/// A finding's `source`: `rule` and `function` are string and function
/// indices, `file` a file index; positional, in the order of
/// `SOURCE_FIELDS`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct JV2Source(pub u32, pub u32, pub u32, pub u32);

/// A finding's `sink`, positional, in the order of `SINK_FIELDS`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct JV2Sink(pub u32, pub u32, pub u32, pub u32, pub u32, pub u32);

/// One record of the `alts` table: one alternative route of a finding,
/// positional, in the order of `ALT_FIELDS`. The strings are indices into
/// the `strings` table, the `route` a list of indices into the `hops`
/// table.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Hash)]
pub struct JV2Alt(
    pub u8,
    pub Vec<u32>,
    pub Vec<u32>,
    pub Vec<u32>,
    pub Vec<Vec<u32>>,
    pub bool,
    pub Vec<Vec<u32>>,
    pub bool,
    pub bool,
    pub Vec<u32>,
    pub bool,
    pub bool,
    pub bool,
    /// `unreachable_call`
    pub bool,
    /// `route_marks`, as string indices
    pub Vec<u32>,
);

/// The `alts` table: each distinct alternative record once, with its
/// lookup map (as `HopTable`).
struct AltTable {
    map: std::collections::HashMap<JV2Alt, u32>,
    items: Vec<JV2Alt>,
}

impl AltTable {
    fn new() -> Self {
        AltTable {
            map: std::collections::HashMap::new(),
            items: Vec::new(),
        }
    }
    fn idx(&mut self, r: JV2Alt) -> u32 {
        if let Some(i) = self.map.get(&r) {
            return *i;
        }
        let i = self.items.len() as u32;
        self.items.push(r.clone());
        self.map.insert(r, i);
        i
    }
}

/// One finding of the `findings` array: positional, in the order of
/// `FINDING_FIELDS`. The strings are indices into the tables, the `route`
/// a list of indices into the `hops` table, the `alternatives` a list of
/// indices into the `alts` table.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct JV2Finding(
    pub JV2Source,
    pub JV2Sink,
    pub Vec<u32>,
    pub u32,
    pub u8,
    pub Vec<u32>,
    pub Vec<u32>,
    pub Vec<Vec<u32>>,
    pub bool,
    pub bool,
    pub Vec<Vec<u32>>,
    pub Vec<u32>,
    pub bool,
    pub Vec<u32>,
    pub bool,
    pub bool,
    pub bool,
    pub Option<u32>,
    pub Vec<u32>,
    pub Vec<u32>,
    /// `repo`
    pub u32,
    /// `key`
    pub u32,
    /// `alternatives`
    pub Vec<u32>,
    /// `unreachable_call`
    pub bool,
    /// `route_marks`, as string indices
    pub Vec<u32>,
);

/// The findings file as the readers hold it: the tables and the findings.
/// The findings keep the order of the version 1 array.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct V2Doc {
    #[serde(default)]
    pub version: u32,
    /// Not 0: the run replaced captured variables by their values (see
    /// `variables`), and the routes are about this form of the program.
    #[serde(default)]
    pub folded_variables: u64,
    /// The captured variables have places of their own (see `captures`), and
    /// the routes name these places.
    #[serde(default)]
    pub own_captures: bool,
    /// The marks of the findings can come from checks (see
    /// `Program::checked_places`).
    #[serde(default)]
    pub checked_places: bool,
    /// The paths can be long (see `set_long_paths`).
    #[serde(default)]
    pub long_paths: bool,
    /// Not 0: one copy stands for the other copies of a function (see
    /// `one_body`), and the routes name this copy.
    #[serde(default)]
    pub joined_copies: usize,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub functions: Vec<String>,
    #[serde(default)]
    pub strings: Vec<String>,
    #[serde(default)]
    pub hop_fields: Vec<String>,
    #[serde(default)]
    pub hops: Vec<HopRec>,
    #[serde(default)]
    pub finding_fields: Vec<String>,
    #[serde(default)]
    pub source_fields: Vec<String>,
    #[serde(default)]
    pub sink_fields: Vec<String>,
    /// Version 3: the alternative routes, in the order of `alt_fields`.
    #[serde(default)]
    pub alt_fields: Vec<String>,
    #[serde(default)]
    pub alts: Vec<JV2Alt>,
    #[serde(default)]
    pub findings: Vec<JV2Finding>,
}

fn fields_of(names: &[&str]) -> Vec<String> {
    names.iter().map(|s| s.to_string()).collect()
}

/// The reader checks the field-name headers against the order it knows:
/// a different order would scramble the fields of every record.
fn check_fields(got: &[String], want: &[&str], what: &str) -> Result<(), String> {
    let got: Vec<&str> = got.iter().map(|s| s.as_str()).collect();
    if got != want {
        return Err(format!("unsupported {what}: {got:?}"));
    }
    Ok(())
}

/// The tables of one set of findings: built in a first pass that converts
/// each finding once and keeps only its strings and hop records (indices,
/// no writer forms held). The writer needs them before the first finding;
/// the streaming pass then resolves indices from them.
/// Put every string of one finding into the tables of the version 2
/// writer. Both table builders call it, so a field the writer looks up
/// is always interned (a missing one panics at the lookup).
/// `numbers` gives the hop numbers of one route of the finding: the route
/// itself (`None`) or the route of an alternative.
fn intern_finding(
    f: &JFinding,
    files: &mut StringTable,
    functions: &mut StringTable,
    strings: &mut StringTable,
    alts: &mut AltTable,
    mut numbers: impl FnMut(
        Option<usize>,
        &mut StringTable,
        &mut StringTable,
        &mut StringTable,
    ) -> Vec<u32>,
) {
    files.idx(&f.source.file);
    functions.idx(&f.source.function);
    strings.idx(&f.repo);
    strings.idx(&f.key);
    strings.idx(&f.source.rule);
    strings.idx(&f.sink.rule);
    strings.idx(&f.sink.class);
    files.idx(&f.sink.file);
    functions.idx(&f.sink.function);
    for k in &f.kinds {
        strings.idx(k);
    }
    for v in &f.value_types {
        strings.idx(v);
    }
    for m in &f.route_marks {
        strings.idx(m);
    }
    for c in &f.sink_callees {
        strings.idx(c);
    }
    functions.idx(&f.meet_function);
    for g in &f.guesses {
        strings.idx(g);
    }
    for g in &f.guess_callees {
        strings.idx(g);
    }
    for set in &f.guess_sets {
        for g in set {
            strings.idx(g);
        }
    }
    for set in &f.guess_set_callees {
        for g in set {
            strings.idx(g);
        }
    }
    numbers(None, files, functions, strings);
    for (n, a) in f.alternatives.iter().enumerate() {
        for g in &a.guesses {
            strings.idx(g);
        }
        for g in &a.guess_callees {
            strings.idx(g);
        }
        for set in &a.guess_sets {
            for g in set {
                strings.idx(g);
            }
        }
        for set in &a.guess_set_callees {
            for g in set {
                strings.idx(g);
            }
        }
        for v in &a.value_types {
            strings.idx(v);
        }
        for m in &a.route_marks {
            strings.idx(m);
        }
        let route = numbers(Some(n), files, functions, strings);
        alts.idx(JV2Alt(
            a.tier,
            route,
            a.guesses.iter().map(|g| strings.map[g]).collect(),
            a.guess_callees.iter().map(|g| strings.map[g]).collect(),
            a.guess_sets
                .iter()
                .map(|set| set.iter().map(|g| strings.map[g]).collect())
                .collect(),
            a.guess_sets_truncated,
            a.guess_set_callees
                .iter()
                .map(|set| set.iter().map(|g| strings.map[g]).collect())
                .collect(),
            a.reached_from_entry,
            a.plain,
            a.value_types.iter().map(|v| strings.map[v]).collect(),
            a.position_ok,
            a.origin_fixed,
            a.widened_only,
            a.unreachable_call,
            a.route_marks.iter().map(|v| strings.map[v]).collect(),
        ));
    }
}

fn intern_hop(
    h: &JHop,
    files: &mut StringTable,
    functions: &mut StringTable,
    strings: &mut StringTable,
    hops: &mut HopTable,
) -> u32 {
    functions.idx(&h.function);
    files.idx(&h.file);
    strings.idx(&h.kind);
    strings.idx(&h.text);
    strings.idx(&h.input);
    strings.idx(&h.output);
    strings.idx(&h.path);
    strings.idx(&h.rule_kind);
    strings.idx(&h.iid);
    if let Some(n) = &h.callee_name {
        strings.idx(n);
    }
    hops.idx(hop_rec(h, files, functions, strings))
}

/// The hop record of a version 3 file: position 3 is the string index of
/// the function's repo-qualified iid, position 9 the string index of the
/// callee's name.
fn hop_rec(
    h: &JHop,
    files: &StringTable,
    functions: &StringTable,
    strings: &StringTable,
) -> HopRec {
    HopRec(
        h.depth,
        strings.map[&h.kind],
        functions.map[&h.function],
        strings.map[&h.iid],
        files.map[&h.file],
        h.line,
        strings.map[&h.text],
        h.step,
        h.site,
        h.callee_name.as_ref().map(|n| strings.map[n]),
        strings.map[&h.input],
        strings.map[&h.output],
        strings.map[&h.path],
        strings.map[&h.rule_kind],
        h.rule_index,
        h.arg,
        h.result,
    )
}

fn findings_v2_tables(
    prog: &Program,
    cat: &Catalog,
    fs: &[Finding],
) -> (
    StringTable,
    StringTable,
    StringTable,
    HopTable,
    AltTable,
    HopNumbers,
) {
    let mut files = StringTable::new();
    let mut functions = StringTable::new();
    let mut strings = StringTable::new();
    let mut hops = HopTable::new();
    let mut alts = AltTable::new();
    let mut known = HopNumbers::default();
    for f in fs {
        let j = finding_without_hops(prog, cat, f);
        intern_finding(
            &j,
            &mut files,
            &mut functions,
            &mut strings,
            &mut alts,
            |n, files, functions, strings| {
                let mut number = |h: &std::rc::Rc<Hop>| {
                    let new =
                        || intern_hop(&hop_json(prog, h), files, functions, strings, &mut hops);
                    *known.entry(std::rc::Rc::as_ptr(h)).or_insert_with(new)
                };
                route_of(f, n).iter().map(&mut number).collect()
            },
        );
    }
    (files, functions, strings, hops, alts, known)
}

/// The number that each hop of the solver has in the hop table.
type HopNumbers = std::collections::HashMap<*const Hop, u32, crate::algebra::Fast>;

/// The route of a finding (`None`) or of one of its alternatives.
fn route_of(f: &Finding, alternative: Option<usize>) -> &Route {
    alternative.map_or(&f.route, |n| &f.alternatives[n].route)
}

/// Resolve the tables of a parsed findings file against its findings:
/// the field-name headers must be the ones the reader knows for the file's
/// version, and every index must fall inside its table, else the file is
/// corrupt. A version 2 file keeps the numeric hop form (function by
/// program index, callee by number, access paths by table index); a
/// version 3 file names the function by its repo-qualified iid, the callee
/// by name, and the access paths by field and map-key names, and carries
/// the alternative routes.
pub fn v2_to_v1_findings(doc: &V2Doc) -> Result<Vec<JFinding>, String> {
    match doc.version {
        0 | 2 => v2_numeric_findings(doc),
        3 => v3_findings(doc),
        v => Err(format!(
            "unsupported findings format version {v}: the reader knows 2 and 3"
        )),
    }
}

/// The findings of a version 2 file: the numeric hop form.
fn v2_numeric_findings(doc: &V2Doc) -> Result<Vec<JFinding>, String> {
    check_fields(&doc.hop_fields, &HOP_FIELDS_V2, "hop_fields")?;
    check_fields(&doc.finding_fields, &FINDING_FIELDS, "finding_fields")?;
    check_fields(&doc.source_fields, &SOURCE_FIELDS, "source_fields")?;
    check_fields(&doc.sink_fields, &SINK_FIELDS, "sink_fields")?;
    let fidx = |i: u32| -> Result<&str, String> {
        doc.files
            .get(i as usize)
            .map(|s| s.as_str())
            .ok_or_else(|| format!("file index {i} outside the files table"))
    };
    let uidx = |i: u32| -> Result<&str, String> {
        doc.functions
            .get(i as usize)
            .map(|s| s.as_str())
            .ok_or_else(|| format!("function index {i} outside the functions table"))
    };
    let sidx = |i: u32| -> Result<&str, String> {
        doc.strings
            .get(i as usize)
            .map(|s| s.as_str())
            .ok_or_else(|| format!("string index {i} outside the strings table"))
    };
    let hidx = |i: u32| -> Result<&HopRec, String> {
        doc.hops
            .get(i as usize)
            .ok_or_else(|| format!("hop index {i} outside the hops table"))
    };
    let hop = |r: &HopRec| -> Result<JHop, String> {
        Ok(JHop {
            depth: r.0,
            kind: sidx(r.1)?.to_string(),
            function: uidx(r.2)?.to_string(),
            fid: r.3,
            iid: String::new(),
            file: fidx(r.4)?.to_string(),
            line: r.5,
            text: sidx(r.6)?.to_string(),
            step: r.7,
            site: r.8,
            callee: r.9,
            callee_name: None,
            input: sidx(r.10)?.to_string(),
            output: sidx(r.11)?.to_string(),
            path: sidx(r.12)?.to_string(),
            rule_kind: sidx(r.13)?.to_string(),
            rule_index: r.14,
            arg: r.15,
            result: r.16,
        })
    };
    let mut out = Vec::with_capacity(doc.findings.len());
    for f in &doc.findings {
        let mut j = jv2_to_v1_body(doc, f)?;
        j.route =
            f.11.iter()
                .map(|i| hop(hidx(*i)?))
                .collect::<Result<Vec<_>, String>>()?;
        out.push(j);
    }
    Ok(out)
}

/// The findings of a version 3 file: the stable hop form, with the
/// alternatives.
fn v3_findings(doc: &V2Doc) -> Result<Vec<JFinding>, String> {
    check_fields(&doc.hop_fields, &HOP_FIELDS, "hop_fields")?;
    check_fields(&doc.finding_fields, &FINDING_FIELDS, "finding_fields")?;
    check_fields(&doc.source_fields, &SOURCE_FIELDS, "source_fields")?;
    check_fields(&doc.sink_fields, &SINK_FIELDS, "sink_fields")?;
    check_fields(&doc.alt_fields, &ALT_FIELDS, "alt_fields")?;
    let fidx = |i: u32| -> Result<&str, String> {
        doc.files
            .get(i as usize)
            .map(|s| s.as_str())
            .ok_or_else(|| format!("file index {i} outside the files table"))
    };
    let uidx = |i: u32| -> Result<&str, String> {
        doc.functions
            .get(i as usize)
            .map(|s| s.as_str())
            .ok_or_else(|| format!("function index {i} outside the functions table"))
    };
    let sidx = |i: u32| -> Result<&str, String> {
        doc.strings
            .get(i as usize)
            .map(|s| s.as_str())
            .ok_or_else(|| format!("string index {i} outside the strings table"))
    };
    let hidx = |i: u32| -> Result<&HopRec, String> {
        doc.hops
            .get(i as usize)
            .ok_or_else(|| format!("hop index {i} outside the hops table"))
    };
    let aidx = |i: u32| -> Result<&JV2Alt, String> {
        doc.alts
            .get(i as usize)
            .ok_or_else(|| format!("alternative index {i} outside the alts table"))
    };
    let hop = |r: &HopRec| -> Result<JHop, String> {
        Ok(JHop {
            depth: r.0,
            kind: sidx(r.1)?.to_string(),
            function: uidx(r.2)?.to_string(),
            fid: 0,
            iid: sidx(r.3)?.to_string(),
            file: fidx(r.4)?.to_string(),
            line: r.5,
            text: sidx(r.6)?.to_string(),
            step: r.7,
            site: r.8,
            callee: None,
            callee_name: r.9.map(|i| sidx(i).map(|s| s.to_string())).transpose()?,
            input: sidx(r.10)?.to_string(),
            output: sidx(r.11)?.to_string(),
            path: sidx(r.12)?.to_string(),
            rule_kind: sidx(r.13)?.to_string(),
            rule_index: r.14,
            arg: r.15,
            result: r.16,
        })
    };
    let alt = |a: &JV2Alt| -> Result<JAlt, String> {
        Ok(JAlt {
            tier: a.0,
            route: a
                .1
                .iter()
                .map(|i| hop(hidx(*i)?))
                .collect::<Result<Vec<_>, String>>()?,
            guesses: a
                .2
                .iter()
                .map(|g| sidx(*g).map(|s| s.to_string()))
                .collect::<Result<Vec<_>, _>>()?,
            guess_callees: a
                .3
                .iter()
                .map(|g| sidx(*g).map(|s| s.to_string()))
                .collect::<Result<Vec<_>, _>>()?,
            guess_sets: a
                .4
                .iter()
                .map(|set| {
                    set.iter()
                        .map(|g| sidx(*g).map(|s| s.to_string()))
                        .collect::<Result<Vec<_>, _>>()
                })
                .collect::<Result<Vec<_>, _>>()?,
            guess_sets_truncated: a.5,
            guess_set_callees: a
                .6
                .iter()
                .map(|set| {
                    set.iter()
                        .map(|g| sidx(*g).map(|s| s.to_string()))
                        .collect::<Result<Vec<_>, _>>()
                })
                .collect::<Result<Vec<_>, _>>()?,
            reached_from_entry: a.7,
            plain: a.8,
            value_types: a
                .9
                .iter()
                .map(|v| sidx(*v).map(|s| s.to_string()))
                .collect::<Result<Vec<_>, _>>()?,
            position_ok: a.10,
            origin_fixed: a.11,
            unreachable_call: a.13,
            widened_only: a.12,
            route_marks: a
                .14
                .iter()
                .map(|v| sidx(*v).map(|s| s.to_string()))
                .collect::<Result<Vec<_>, _>>()?,
        })
    };
    let mut out = Vec::with_capacity(doc.findings.len());
    for f in &doc.findings {
        let mut j = jv2_to_v1_body(doc, f)?;
        j.route =
            f.11.iter()
                .map(|i| hop(hidx(*i)?))
                .collect::<Result<Vec<_>, String>>()?;
        j.alternatives =
            f.22.iter()
                .map(|i| alt(aidx(*i)?))
                .collect::<Result<Vec<_>, String>>()?;
        out.push(j);
    }
    Ok(out)
}

/// The fields of a finding that the versions share: source, sink and the
/// tables' lists, before the route resolves.
fn jv2_to_v1_body(doc: &V2Doc, f: &JV2Finding) -> Result<JFinding, String> {
    let fidx = |i: u32| -> Result<&str, String> {
        doc.files
            .get(i as usize)
            .map(|s| s.as_str())
            .ok_or_else(|| format!("file index {i} outside the files table"))
    };
    let uidx = |i: u32| -> Result<&str, String> {
        doc.functions
            .get(i as usize)
            .map(|s| s.as_str())
            .ok_or_else(|| format!("function index {i} outside the functions table"))
    };
    let sidx = |i: u32| -> Result<&str, String> {
        doc.strings
            .get(i as usize)
            .map(|s| s.as_str())
            .ok_or_else(|| format!("string index {i} outside the strings table"))
    };
    Ok(JFinding {
        source: JSource {
            rule: sidx(f.0 .0)?.to_string(),
            file: fidx(f.0 .1)?.to_string(),
            line: f.0 .2,
            function: uidx(f.0 .3)?.to_string(),
        },
        sink: JSink {
            rule: sidx(f.1 .0)?.to_string(),
            class: sidx(f.1 .1)?.to_string(),
            file: fidx(f.1 .2)?.to_string(),
            line: f.1 .3,
            function: uidx(f.1 .4)?.to_string(),
            arg: f.1 .5,
        },
        kinds: f
            .2
            .iter()
            .map(|k| sidx(*k).map(|s| s.to_string()))
            .collect::<Result<Vec<_>, _>>()?,
        meet_function: uidx(f.3)?.to_string(),
        tier: f.4,
        guesses: f
            .5
            .iter()
            .map(|g| sidx(*g).map(|s| s.to_string()))
            .collect::<Result<Vec<_>, _>>()?,
        guess_callees: f
            .6
            .iter()
            .map(|g| sidx(*g).map(|s| s.to_string()))
            .collect::<Result<Vec<_>, _>>()?,
        guess_sets: f
            .7
            .iter()
            .map(|set| {
                set.iter()
                    .map(|g| sidx(*g).map(|s| s.to_string()))
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<Vec<_>, _>>()?,
        guess_sets_truncated: f.8,
        reached_from_entry: f.9,
        plain: f.12,
        value_types: f
            .13
            .iter()
            .map(|k| sidx(*k).map(|s| s.to_string()))
            .collect::<Result<Vec<_>, _>>()?,
        position_ok: f.14,
        origin_fixed: f.15,
        widened_only: f.16,
        covered_by: f.17,
        also_sources: f.18.clone(),
        sink_callees: f
            .19
            .iter()
            .map(|k| sidx(*k).map(|s| s.to_string()))
            .collect::<Result<Vec<_>, _>>()?,
        repo: sidx(f.20)?.to_string(),
        key: sidx(f.21)?.to_string(),
        unreachable_call: f.23,
        route_marks: f
            .24
            .iter()
            .map(|k| sidx(*k).map(|s| s.to_string()))
            .collect::<Result<Vec<_>, String>>()?,
        guess_set_callees: f
            .10
            .iter()
            .map(|set| {
                set.iter()
                    .map(|g| sidx(*g).map(|s| s.to_string()))
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<Vec<_>, String>>()?,
        route: Vec::new(),
        alternatives: Vec::new(),
    })
}

/// Convert one writer form to its version 3 form, resolving indices from
/// the lookup maps of the tables.
/// `numbers`: the hop numbers of one route, as in [`intern_finding`].
fn finding_v2(
    j: JFinding,
    files: &std::collections::HashMap<String, u32>,
    functions: &std::collections::HashMap<String, u32>,
    strings: &std::collections::HashMap<String, u32>,
    alts: &std::collections::HashMap<JV2Alt, u32>,
    numbers: impl Fn(&JFinding, Option<usize>) -> Vec<u32>,
) -> JV2Finding {
    let fidx = |s: &str| files[s];
    let uidx = |s: &str| functions[s];
    let sidx = |s: &str| strings[s];
    let route = numbers(&j, None);
    let alternatives = j
        .alternatives
        .iter()
        .enumerate()
        .map(|(n, a)| {
            let rec = JV2Alt(
                a.tier,
                numbers(&j, Some(n)),
                a.guesses.iter().map(|g| sidx(g)).collect(),
                a.guess_callees.iter().map(|g| sidx(g)).collect(),
                a.guess_sets
                    .iter()
                    .map(|set| set.iter().map(|g| sidx(g)).collect())
                    .collect(),
                a.guess_sets_truncated,
                a.guess_set_callees
                    .iter()
                    .map(|set| set.iter().map(|g| sidx(g)).collect())
                    .collect(),
                a.reached_from_entry,
                a.plain,
                a.value_types.iter().map(|v| sidx(v)).collect(),
                a.position_ok,
                a.origin_fixed,
                a.widened_only,
                a.unreachable_call,
                a.route_marks.iter().map(|v| sidx(v)).collect(),
            );
            alts[&rec]
        })
        .collect();
    JV2Finding(
        JV2Source(
            sidx(&j.source.rule),
            fidx(&j.source.file),
            j.source.line,
            uidx(&j.source.function),
        ),
        JV2Sink(
            sidx(&j.sink.rule),
            sidx(&j.sink.class),
            fidx(&j.sink.file),
            j.sink.line,
            uidx(&j.sink.function),
            j.sink.arg,
        ),
        j.kinds.iter().map(|k| sidx(k)).collect(),
        uidx(&j.meet_function),
        j.tier,
        j.guesses.iter().map(|g| sidx(g)).collect(),
        j.guess_callees.iter().map(|g| sidx(g)).collect(),
        j.guess_sets
            .iter()
            .map(|set| set.iter().map(|g| sidx(g)).collect())
            .collect(),
        j.guess_sets_truncated,
        j.reached_from_entry,
        j.guess_set_callees
            .iter()
            .map(|set| set.iter().map(|g| sidx(g)).collect())
            .collect(),
        route,
        j.plain,
        j.value_types.iter().map(|v| sidx(v)).collect(),
        j.position_ok,
        j.origin_fixed,
        j.widened_only,
        j.covered_by,
        j.also_sources.clone(),
        j.sink_callees.iter().map(|v| sidx(v)).collect(),
        sidx(&j.repo),
        sidx(&j.key),
        alternatives,
        j.unreachable_call,
        j.route_marks.iter().map(|v| sidx(v)).collect(),
    )
}

/// The hop record of the version 3 form: the function by its iid, the
/// callee by name.
fn hop_rec_v2(
    h: &JHop,
    files: &std::collections::HashMap<String, u32>,
    functions: &std::collections::HashMap<String, u32>,
    strings: &std::collections::HashMap<String, u32>,
) -> HopRec {
    HopRec(
        h.depth,
        strings[&h.kind],
        functions[&h.function],
        strings[&h.iid],
        files[&h.file],
        h.line,
        strings[&h.text],
        h.step,
        h.site,
        h.callee_name.as_ref().map(|n| strings[n]),
        strings[&h.input],
        strings[&h.output],
        strings[&h.path],
        strings[&h.rule_kind],
        h.rule_index,
        h.arg,
        h.result,
    )
}

/// The streaming findings of the version 2 file: a sequence converted one
/// finding at a time, as in version 1, with the indices of the tables.
struct FindingsV2Seq<'a> {
    prog: &'a Program,
    cat: &'a Catalog,
    fs: &'a [Finding],
    files: &'a std::collections::HashMap<String, u32>,
    functions: &'a std::collections::HashMap<String, u32>,
    strings: &'a std::collections::HashMap<String, u32>,
    hops: &'a HopNumbers,
    alts: &'a std::collections::HashMap<JV2Alt, u32>,
    /// The largest single writer form seen while the elements streamed
    /// (the memory the writer holds at any moment, as in version 1).
    peak_element: std::sync::atomic::AtomicU64,
}

impl serde::Serialize for FindingsV2Seq<'_> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let mut seq = s.serialize_seq(Some(self.fs.len()))?;
        for f in self.fs {
            let j = finding_without_hops(self.prog, self.cat, f);
            let b = json_finding_bytes(std::slice::from_ref(&j)) as u64;
            self.peak_element
                .fetch_max(b, std::sync::atomic::Ordering::Relaxed);
            let number = |h: &std::rc::Rc<Hop>| self.hops[&std::rc::Rc::as_ptr(h)];
            let v = finding_v2(
                j,
                self.files,
                self.functions,
                self.strings,
                self.alts,
                |_, n| route_of(f, n).iter().map(number).collect(),
            );
            seq.serialize_element(&v)?;
        }
        seq.end()
    }
}

/// The version 3 findings file: compact JSON, one finding at a time. The
/// tables come from a first pass over the findings; the findings stream
/// exactly as in version 1, in the same order. Returns the write times
/// and bytes as `write_json`, plus the bytes of the largest single writer
/// form the stream held.
pub fn write_findings_json(
    path: &str,
    prog: &Program,
    cat: &Catalog,
    fs: &[Finding],
) -> Result<(u64, u64, u64, u64), String> {
    use serde::ser::SerializeStruct;
    use serde::Serializer as _;
    let (files, functions, strings, hops, alts, known) = findings_v2_tables(prog, cat, fs);
    let out = {
        let t = Instant::now();
        let f = std::fs::File::create(path).map_err(|e| format!("{path}: {e}"))?;
        let mut w = std::io::BufWriter::with_capacity(1 << 20, f);
        let mut st = serde_json::Serializer::new(&mut w);
        let mut s = st
            .serialize_struct("FindingsV3", 13)
            .map_err(|e| e.to_string())?;
        s.serialize_field("format", FINDINGS_FORMAT)
            .map_err(|e| e.to_string())?;
        s.serialize_field("version", &FINDINGS_VERSION)
            .map_err(|e| e.to_string())?;
        if prog.folded_variables > 0 {
            s.serialize_field("folded_variables", &prog.folded_variables)
                .map_err(|e| e.to_string())?;
        }
        if prog.captures.on() {
            s.serialize_field("own_captures", &true)
                .map_err(|e| e.to_string())?;
        }
        if prog.checked_places {
            s.serialize_field("checked_places", &true)
                .map_err(|e| e.to_string())?;
        }
        if crate::algebra::long_paths() {
            s.serialize_field("long_paths", &true)
                .map_err(|e| e.to_string())?;
        }
        if prog.joined.copies > 0 {
            s.serialize_field("joined_copies", &prog.joined.copies)
                .map_err(|e| e.to_string())?;
        }
        s.serialize_field("files", &files.items)
            .map_err(|e| e.to_string())?;
        s.serialize_field("functions", &functions.items)
            .map_err(|e| e.to_string())?;
        s.serialize_field("strings", &strings.items)
            .map_err(|e| e.to_string())?;
        s.serialize_field("hop_fields", &fields_of(&HOP_FIELDS))
            .map_err(|e| e.to_string())?;
        s.serialize_field("hops", &hops.items)
            .map_err(|e| e.to_string())?;
        s.serialize_field("finding_fields", &fields_of(&FINDING_FIELDS))
            .map_err(|e| e.to_string())?;
        s.serialize_field("source_fields", &fields_of(&SOURCE_FIELDS))
            .map_err(|e| e.to_string())?;
        s.serialize_field("sink_fields", &fields_of(&SINK_FIELDS))
            .map_err(|e| e.to_string())?;
        s.serialize_field("alt_fields", &fields_of(&ALT_FIELDS))
            .map_err(|e| e.to_string())?;
        s.serialize_field("alts", &alts.items)
            .map_err(|e| e.to_string())?;
        let seq = FindingsV2Seq {
            prog,
            cat,
            fs,
            files: &files.map,
            functions: &functions.map,
            strings: &strings.map,
            hops: &known,
            alts: &alts.map,
            peak_element: std::sync::atomic::AtomicU64::new(0),
        };
        s.serialize_field("findings", &seq)
            .map_err(|e| e.to_string())?;
        s.end().map_err(|e| e.to_string())?;
        use std::io::Write;
        w.write_all(b"\n").map_err(|e| format!("{path}: {e}"))?;
        w.flush().map_err(|e| format!("{path}: {e}"))?;
        let serde_ns = t.elapsed().as_nanos() as u64;
        let file_ns = t.elapsed().as_nanos() as u64 - serde_ns;
        let path_len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        (
            serde_ns,
            file_ns,
            path_len,
            seq.peak_element.load(std::sync::atomic::Ordering::Relaxed),
        )
    };
    Ok(out)
}

/// The tables of one set of writer-form findings (as `findings_v2_tables`,
/// from the writer forms themselves — the `select` view holds no program).
fn findings_v2_tables_j(
    fs: &[JFinding],
) -> (StringTable, StringTable, StringTable, HopTable, AltTable) {
    let mut files = StringTable::new();
    let mut functions = StringTable::new();
    let mut strings = StringTable::new();
    let mut hops = HopTable::new();
    let mut alts = AltTable::new();
    for f in fs {
        intern_finding(
            f,
            &mut files,
            &mut functions,
            &mut strings,
            &mut alts,
            |n, files, functions, strings| {
                let route = n.map_or(&f.route, |n| &f.alternatives[n].route);
                route
                    .iter()
                    .map(|h| intern_hop(h, files, functions, strings, &mut hops))
                    .collect()
            },
        );
    }
    (files, functions, strings, hops, alts)
}

/// The `select` output: the findings the profile keeps, in the version 3
/// form with the key order of the writer (`format` first). The finding
/// indices of the `all` profile are the input's; in a narrower view the
/// covered findings are gone, so `also_sources` (their indices) is empty.
/// A record passes a profile on any of its routes; the shown record has
/// the best passing route as its primary, the rest as alternatives.
pub fn select_json(text: &str, cat: &Catalog, profile: &str) -> Result<String, String> {
    let (fs, _) = parse_findings_v2(text)?;
    let mut kept: Vec<JFinding> = fs
        .iter()
        .filter(|f| profile_keeps(cat, f, profile))
        .map(|f| rotate_to_best_passing(f.clone(), cat, profile))
        .collect();
    if profile != "all" {
        for f in &mut kept {
            f.also_sources.clear();
        }
    }
    findings_v2_text(kept)
}

/// Put the best route that passes the profile first: its data becomes the
/// record's own, the other routes stand as alternatives. When no route
/// passes (a record kept by a `keep_typed` list, or the `all` profile),
/// the record stands as it is.
fn rotate_to_best_passing(mut f: JFinding, cat: &Catalog, profile: &str) -> JFinding {
    if profile == "all" {
        return f;
    }
    let p = cat.profiles.iter().find(|p| p.name == profile);
    let drop_widened = p.is_some_and(|p| p.drop_widened_only);
    let max_tier = p.and_then(|p| p.max_tier);
    let route_ok = |r: &JAlt| -> bool {
        if drop_widened && r.widened_only {
            return false;
        }
        if let Some(max) = max_tier {
            if r.tier > max {
                return false;
            }
        }
        route_passes(cat, &f.sink.class, r.plain, r.position_ok)
    };
    let mut routes: Vec<JAlt> = Vec::with_capacity(f.alternatives.len() + 1);
    routes.push(JAlt {
        tier: f.tier,
        route: std::mem::take(&mut f.route),
        guesses: std::mem::take(&mut f.guesses),
        guess_callees: std::mem::take(&mut f.guess_callees),
        guess_sets: std::mem::take(&mut f.guess_sets),
        guess_sets_truncated: f.guess_sets_truncated,
        guess_set_callees: std::mem::take(&mut f.guess_set_callees),
        reached_from_entry: f.reached_from_entry,
        plain: f.plain,
        value_types: std::mem::take(&mut f.value_types),
        position_ok: f.position_ok,
        origin_fixed: f.origin_fixed,
        unreachable_call: f.unreachable_call,
        widened_only: f.widened_only,
        route_marks: std::mem::take(&mut f.route_marks),
    });
    routes.extend(std::mem::take(&mut f.alternatives));
    let best = routes
        .iter()
        .enumerate()
        .filter(|(_, r)| route_ok(r))
        .min_by_key(|(_, r)| (r.tier, r.widened_only as u8, r.guesses.len()))
        .map(|(i, _)| i);
    let Some(best) = best else {
        // no route passes: keep the record as the input held it
        f.route = routes.remove(0).route;
        f.alternatives = routes;
        return f;
    };
    let chosen = routes.swap_remove(best);
    f.tier = chosen.tier;
    f.route = chosen.route;
    f.guesses = chosen.guesses;
    f.guess_callees = chosen.guess_callees;
    f.guess_sets = chosen.guess_sets;
    f.guess_sets_truncated = chosen.guess_sets_truncated;
    f.guess_set_callees = chosen.guess_set_callees;
    f.reached_from_entry = chosen.reached_from_entry;
    f.plain = chosen.plain;
    f.value_types = chosen.value_types;
    f.position_ok = chosen.position_ok;
    f.origin_fixed = chosen.origin_fixed;
    f.unreachable_call = chosen.unreachable_call;
    f.widened_only = chosen.widened_only;
    f.route_marks = chosen.route_marks;
    // the routes that remain, best first
    routes.sort_by_key(|r: &JAlt| (r.tier, r.widened_only as u8, r.guesses.len()));
    f.alternatives = routes;
    f
}

/// The class test of one route: `plain` (or the class has no barrier list)
/// AND the position the class requires is possible.
fn route_passes(cat: &Catalog, class: &str, plain: bool, position_ok: bool) -> bool {
    let ci = cat.classes.iter().position(|c| c == class);
    let barrier_empty = ci.is_none_or(|i| cat.class_barriers[i].is_empty());
    let req = ci.map_or(0, |i| cat.class_requires_position[i]);
    (plain || barrier_empty) && (req == 0 || position_ok)
}

/// The version 3 text of parsed findings, with the key order of the writer
/// (`format` first).
fn findings_v2_text(kept: Vec<JFinding>) -> Result<String, String> {
    use serde::ser::SerializeStruct;
    use serde::Serializer as _;
    let (files, functions, strings, hops, alts) = findings_v2_tables_j(&kept);
    let findings: Vec<JV2Finding> = kept
        .into_iter()
        .map(|j| {
            finding_v2(
                j,
                &files.map,
                &functions.map,
                &strings.map,
                &alts.map,
                |j, n| {
                    let route = n.map_or(&j.route, |n| &j.alternatives[n].route);
                    let record = |h| hop_rec_v2(h, &files.map, &functions.map, &strings.map);
                    route.iter().map(|h| hops.map[&record(h)]).collect()
                },
            )
        })
        .collect();
    let mut buf = Vec::new();
    {
        let mut st = serde_json::Serializer::new(&mut buf);
        let mut s = st
            .serialize_struct("FindingsV3", 13)
            .map_err(|e| e.to_string())?;
        s.serialize_field("format", FINDINGS_FORMAT)
            .map_err(|e| e.to_string())?;
        s.serialize_field("version", &FINDINGS_VERSION)
            .map_err(|e| e.to_string())?;
        s.serialize_field("files", &files.items)
            .map_err(|e| e.to_string())?;
        s.serialize_field("functions", &functions.items)
            .map_err(|e| e.to_string())?;
        s.serialize_field("strings", &strings.items)
            .map_err(|e| e.to_string())?;
        s.serialize_field("hop_fields", &fields_of(&HOP_FIELDS))
            .map_err(|e| e.to_string())?;
        s.serialize_field("hops", &hops.items)
            .map_err(|e| e.to_string())?;
        s.serialize_field("finding_fields", &fields_of(&FINDING_FIELDS))
            .map_err(|e| e.to_string())?;
        s.serialize_field("source_fields", &fields_of(&SOURCE_FIELDS))
            .map_err(|e| e.to_string())?;
        s.serialize_field("sink_fields", &fields_of(&SINK_FIELDS))
            .map_err(|e| e.to_string())?;
        s.serialize_field("alt_fields", &fields_of(&ALT_FIELDS))
            .map_err(|e| e.to_string())?;
        s.serialize_field("alts", &alts.items)
            .map_err(|e| e.to_string())?;
        s.serialize_field("findings", &findings)
            .map_err(|e| e.to_string())?;
        s.end().map_err(|e| e.to_string())?;
    }
    buf.push(b'\n');
    String::from_utf8(buf).map_err(|e| e.to_string())
}

/// The findings as one JSON array, converted one finding at a time: each
/// element is built when the serialiser reaches it and dropped after it is
/// written. The bytes are the same as serialising `findings_json(..)` —
/// the same sequence, in the same order, with the same length hint.
struct FindingsJson<'a> {
    prog: &'a Program,
    cat: &'a Catalog,
    fs: &'a [Finding],
    /// The largest single writer form seen while the elements streamed:
    /// the memory the writer holds at any moment (the census reports it).
    peak_element: std::sync::atomic::AtomicU64,
}

impl serde::Serialize for FindingsJson<'_> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let mut seq = s.serialize_seq(Some(self.fs.len()))?;
        for f in self.fs {
            let j = finding_json(self.prog, self.cat, f);
            let b = json_finding_bytes(std::slice::from_ref(&j)) as u64;
            self.peak_element
                .fetch_max(b, std::sync::atomic::Ordering::Relaxed);
            seq.serialize_element(&j)?;
        }
        seq.end()
    }
}

/// Write the version 1 findings array with the streaming converter: one
/// writer form of a finding stands in memory at a time. `expand-findings`
/// uses it to write back the old form.
pub fn write_findings_v1(
    path: &str,
    prog: &Program,
    cat: &Catalog,
    fs: &[Finding],
) -> Result<(u64, u64, u64, u64), String> {
    let stream = FindingsJson {
        prog,
        cat,
        fs,
        peak_element: std::sync::atomic::AtomicU64::new(0),
    };
    let out = write_json(path, &stream)?;
    let peak = stream
        .peak_element
        .load(std::sync::atomic::Ordering::Relaxed);
    Ok((out.0, out.1, out.2, peak))
}

use crate::mem::peak_rss_bytes;

/// The exit code of a run that stopped at the memory limit.
const EXIT_MEMORY: i32 = 3;

/// One option of `run`: its name, what its value is, and what it does.
type Opt = (&'static str, &'static str, &'static str);

const RUN_OPTIONS: &[Opt] = &[
    (
        "flow-ir",
        "DIR",
        "The facts of one repository, as the frontend writes them. It can come more than once.",
    ),
    (
        "rules",
        "FILE",
        "A rule file: sources, sinks, summaries, checks. It can come more than once.",
    ),
    ("out", "FILE", "The findings (JSON)."),
    ("stats", "FILE", "Counts and times of the run (JSON)."),
    (
        "answers",
        "FILE",
        "Which field of a request comes back in which field of the answer (JSON lines).",
    ),
    (
        "sources",
        "all|requests",
        "The values to follow: all, or only the data of requests. Default: all.",
    ),
    (
        "limits",
        "NAME=N,...",
        "Other limits than those of the settings, for example paths_per_node=16.",
    ),
    (
        "threads",
        "N",
        "The threads that solve. The result is the same for each number. Default: 1.",
    ),
    (
        "max-rss-mb",
        "N",
        "Stop with exit code 3 when the process has used more memory. 0: no limit. Default: 14000.",
    ),
    (
        "progress",
        "SECONDS",
        "Write progress lines to stderr. One thread solves then.",
    ),
    (
        "settings",
        "product|bare",
        "The settings to start from. bare: each switch is off, small limits. Default: product.",
    ),
];

/// The options that only help to work on the engine; the switches of
/// `settings::SWITCHES` belong to them too.
const RUN_OPTIONS_FOR_WORK: &[Opt] = &[
    (
        "classes",
        "LIST",
        "Only these sink classes (a,b), or all but these (-a,-b).",
    ),
    (
        "refuted",
        "FILE",
        "Steps and calls that move no data (JSON lines).",
    ),
    (
        "why-not",
        "FILE",
        "Questions why a value does not reach a place; the answers go to stdout.",
    ),
    (
        "trace-sink",
        "FILE:LINE",
        "Write how data comes to the sink at this line.",
    ),
    (
        "trace-fn",
        "NAME,...",
        "Write the summaries of these functions.",
    ),
    (
        "trace-rows",
        "N",
        "The rows of each port in a trace, with more details of each row.",
    ),
    (
        "trace-ports",
        "N",
        "The ports of each function in a trace. Default: 40.",
    ),
    (
        "trace-port",
        "PREFIX,...",
        "Only the ports whose name starts so.",
    ),
    (
        "trace-facts",
        "N",
        "The facts of each step in a trace. Default: 8.",
    ),
];

fn run_help() -> String {
    let mut out = String::from("usage: flow run --flow-ir DIR [--flow-ir DIR]... --rules FILE [--rules FILE]... --out FILE [options]\n\n");
    let line =
        |(name, value, text): &Opt| format!("  {:<28} {text}\n", format!("--{name} {value}"));
    RUN_OPTIONS.iter().for_each(|o| out.push_str(&line(o)));
    out.push_str("\nFor work on the engine:\n");
    RUN_OPTIONS_FOR_WORK
        .iter()
        .for_each(|o| out.push_str(&line(o)));
    crate::settings::SWITCHES
        .iter()
        .for_each(|s| out.push_str(&line(&(s.name, "on|off", s.help))));
    out.push_str("\nExit codes: 0 done, 2 error, 3 stopped at the memory limit.\n");
    out
}

/// The settings of a run: `--settings`, and each other option over it.
fn settings_of(a: &Args) -> Result<Settings, String> {
    let name = a.opt("settings").unwrap_or("product");
    let mut s = Settings::named(name)
        .ok_or_else(|| format!("--settings needs product or bare, got {name}"))?;
    for switch in crate::settings::SWITCHES {
        if let Some(value) = a.opt(switch.name) {
            s.set_switch(switch.name, value)?;
        }
    }
    s.sources = match a.opt("sources") {
        None => s.sources,
        Some("all") => Sources::All,
        Some("requests") => Sources::Requests,
        Some(v) => return Err(format!("--sources needs all or requests, got {v}")),
    };
    if let Some(list) = a.opt("classes") {
        s.classes = Some(list.to_string());
    }
    if let Some(v) = a.opt("threads") {
        let n = v.parse().ok().filter(|n| *n > 0);
        s.threads = n.ok_or(format!(
            "--threads needs a number of threads from 1, got {v}"
        ))?;
    }
    if let Some(n) = a.number("max-rss-mb")? {
        s.set_max_rss_mb(n);
    }
    if let Some(list) = a.opt("limits") {
        s.set_limits(list)?;
    }
    s.check()?;
    Ok(s)
}

struct Args {
    map: BTreeMap<String, String>,
    /// The values of `--rules`, which may come more than once.
    rules: Vec<PathBuf>,
    /// The values of `--flow-ir`, which may come more than once: one dir is
    /// one repository, and all of them load into one program.
    flow_irs: Vec<PathBuf>,
}

impl Args {
    fn parse(args: &[String], allowed: &[&str]) -> Result<Args, String> {
        let mut a = Args {
            map: BTreeMap::new(),
            rules: Vec::new(),
            flow_irs: Vec::new(),
        };
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            let Some(name) = arg.strip_prefix("--") else {
                return Err(format!("unexpected argument {arg}"));
            };
            // the old name of the option
            let name = if name == "catalog" { "rules" } else { name };
            if !allowed.contains(&name) {
                return Err(format!("unknown option {arg}"));
            }
            let Some(value) = args.next() else {
                return Err(format!("{arg} needs a value"));
            };
            match name {
                "rules" => a.rules.push(value.into()),
                "flow-ir" => a.flow_irs.push(value.into()),
                _ => {}
            }
            a.map.insert(name.to_string(), value.clone());
        }
        Ok(a)
    }
    fn need(&self, k: &str) -> Result<&str, String> {
        self.map
            .get(k)
            .map(|s| s.as_str())
            .ok_or_else(|| format!("--{k} is required"))
    }
    fn opt(&self, k: &str) -> Option<&str> {
        self.map.get(k).map(|s| s.as_str())
    }
    /// The value of an option that is a number.
    fn number(&self, k: &str) -> Result<Option<u64>, String> {
        let Some(v) = self.opt(k) else {
            return Ok(None);
        };
        v.parse()
            .map(Some)
            .map_err(|_| format!("--{k} needs a number, got {v}"))
    }
}

/// Load the program and the rules, for a command that reads finished
/// findings.
fn load_all(a: &Args) -> Result<(Program, Catalog), String> {
    a.need("flow-ir")?;
    a.need("rules")?;
    let mut prog = engine::load_program(&a.flow_irs)?;
    let cat = engine::load_rules(&a.rules, &mut prog)?;
    crate::used_interface::name_calls(&mut prog, &cat);
    crate::like::mark_calls(&mut prog, &cat);
    // The row-only candidates of the closed interface sites whose static
    // callee carries catalog rows (a no-op for a manifest that states no
    // closed site).
    let _ = crate::solve::add_row_only_candidates(&mut prog, &cat);
    // the calls that render a sink argument through a method of its type
    // (sink rows with `via`; a no-op for a catalog without them)
    let _ = crate::solve::add_render_sites(&mut prog, &cat);
    if prog.duplicate_functions > 0 {
        eprintln!(
            "flow: {} function(s) occur twice with equal content; each is kept once",
            prog.duplicate_functions
        );
    }
    Ok((prog, cat))
}

/// Write a JSON file. Returns `(serde_ns, file_ns, bytes)`: the time to
/// serialise, the time to write the file, and the size of the text. The
/// bytes stream into a buffered writer, so a large findings file is never
/// held twice (the serialised text and the buffer); the output is the same
/// as `to_string_pretty` would give.
fn write_json<T: Serialize>(path: &str, v: &T) -> Result<(u64, u64, u64), String> {
    let t = Instant::now();
    let f = std::fs::File::create(path).map_err(|e| format!("{path}: {e}"))?;
    let mut w = std::io::BufWriter::with_capacity(1 << 20, f);
    serde_json::to_writer_pretty(&mut w, v).map_err(|e| format!("{path}: {e}"))?;
    let serde_ns = t.elapsed().as_nanos() as u64;
    use std::io::Write;
    w.write_all(b"\n").map_err(|e| format!("{path}: {e}"))?;
    w.flush().map_err(|e| format!("{path}: {e}"))?;
    let file_ns = t.elapsed().as_nanos() as u64 - serde_ns;
    let path_len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    Ok((serde_ns, file_ns, path_len))
}

/// The nanoseconds the progress lines took so far.
fn progress_spent(sv: &Solver<MinSets>) -> u64 {
    sv.progress.as_ref().map(|p| p.spent_ns()).unwrap_or(0)
}

/// Does the file of a function end with the path the trace asked for?
fn file_suffix_match(haystack: &str, needle: &str) -> bool {
    haystack == needle || haystack.ends_with(&format!("/{needle}")) || haystack.ends_with(needle)
}

/// How much a trace shows. `--trace-rows` also turns on the extra row text
/// and the cut-site lines.
struct TraceOptions {
    rows: Option<usize>,
    ports: usize,
    /// The `Debug` text of a port must start with one of them.
    port_prefixes: Vec<String>,
}

impl TraceOptions {
    fn of(a: &Args) -> Result<TraceOptions, String> {
        let names = a.opt("trace-port").unwrap_or("").split(',');
        Ok(TraceOptions {
            rows: a.number("trace-rows")?.map(|n| n as usize),
            ports: a.number("trace-ports")?.unwrap_or(40) as usize,
            port_prefixes: names
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect(),
        })
    }
}

/// Set the trace of `--trace-sink` and `--trace-fn`. It is output only: it
/// changes no result.
fn set_trace(a: &Args, sv: &mut Solver<MinSets>) -> Result<(), String> {
    let (prog, cat) = (sv.prog, sv.cat);
    if a.opt("trace-sink").is_some() || a.opt("trace-fn").is_some() {
        let mut t = crate::trace::Trace::default();
        let mut funcs: Vec<u32> = Vec::new();
        if let Some(spec) = a.opt("trace-fn") {
            for name in spec.split(',') {
                match prog.funcs.iter().position(|f| f.name == name) {
                    Some(i) => funcs.push(i as u32),
                    None => eprintln!("trace: no function named {name}"),
                }
            }
        }
        if let Some(spec) = a.opt("trace-sink") {
            let (file, line) = spec
                .rsplit_once(':')
                .ok_or_else(|| format!("--trace-sink needs file:line, got {spec}"))?;
            let line: u32 = line
                .parse()
                .map_err(|_| format!("--trace-sink needs file:line, got {spec}"))?;
            // the function and site of the sink call: a function whose file
            // ends with `file` and a site on that line whose callee matches a
            // sink rule; else any site on that line
            let mut hit: Option<(u32, u32)> = None;
            let mut any: Option<(u32, u32)> = None;
            for (i, f) in prog.funcs.iter().enumerate() {
                if !file_suffix_match(&f.file, file) {
                    continue;
                }
                for (si, site) in f.flow.sites.iter().enumerate() {
                    if site.line != line {
                        continue;
                    }
                    let names: Vec<String> = f.sites[si]
                        .candidates
                        .iter()
                        .map(|c| prog.callee_name(c.callee).to_string())
                        .collect();
                    any = any.or(Some((i as u32, si as u32)));
                    if cat.sinks.iter().any(|s| names.contains(&s.callee)) {
                        hit = hit.or(Some((i as u32, si as u32)));
                    }
                }
            }
            let found = hit.or(any);
            match found {
                Some((fid, si)) => {
                    t.sink_gsite = Some(prog.site_gid(fid, si));
                    let f = &prog.funcs[fid as usize];
                    t.sink_callees = f.sites[si as usize]
                        .candidates
                        .iter()
                        .map(|c| prog.callee_name(c.callee).to_string())
                        .collect();
                    // record the deliveries into the functions on the static
                    // backward call graph of the sink function, so the walk
                    // has the edges
                    let mut closure: Vec<u32> = vec![fid];
                    let mut depth = 0usize;
                    while depth < 6 && closure.len() < 200 {
                        depth += 1;
                        let names: Vec<String> = closure
                            .iter()
                            .map(|&g| prog.funcs[g as usize].name.clone())
                            .collect();
                        let mut more: Vec<u32> = Vec::new();
                        for (cfi, cf) in prog.funcs.iter().enumerate() {
                            if !cf.has_body() {
                                continue;
                            }
                            let cfi = cfi as u32;
                            if closure.contains(&cfi) || more.contains(&cfi) {
                                continue;
                            }
                            for site in &cf.sites {
                                let is_caller = site.candidates.iter().any(|cand| {
                                    matches!(cand.callee, Callee::Func(g)
                                        if names.contains(&prog.funcs[g as usize].name))
                                });
                                if is_caller {
                                    more.push(cfi);
                                    break;
                                }
                            }
                        }
                        closure.extend(more);
                    }
                    for g in closure {
                        if !funcs.contains(&g) {
                            funcs.push(g);
                        }
                    }
                }
                None => eprintln!("trace: no site at {file}:{line}"),
            }
            if let Some((fid, si)) = found {
                eprintln!(
                    "trace: sink site in {} at site {si} ({}:{line})",
                    prog.funcs[fid as usize].name, prog.funcs[fid as usize].file
                );
            }
        }
        t.funcs = funcs;
        t.facts_cap = a.number("trace-facts")?.unwrap_or(8) as usize;
        sv.trace = Some(t);
    }
    Ok(())
}

/// The trace report: printed after the solve, to stderr. Output only.
fn print_trace(a: &Args, options: &TraceOptions, sv: &Solver<MinSets>, t: &crate::trace::Trace) {
    let (prog, cat) = (sv.prog, sv.cat);
    let rows_cap = options.rows.unwrap_or(12);
    let ports_cap = options.ports;
    let extras = options.rows.is_some();
    for name in a.opt("trace-fn").unwrap_or("").split(',') {
        if name.is_empty() {
            continue;
        }
        if let Some(i) = prog.funcs.iter().position(|f| f.name == name) {
            eprintln!(
                "trace function {name} ({} rows):",
                sv.summaries[i].as_ref().map_or(0, |s| s.rows.len())
            );
            let mut namer = crate::trace::FieldNamer::default();
            for l in crate::trace::summary_rows(
                prog,
                cat,
                sv.summaries[i].as_ref().unwrap(),
                rows_cap,
                ports_cap,
                extras,
                &options.port_prefixes,
                &mut namer,
            ) {
                eprintln!("{l}");
            }
            // The cut sites of this function: the pairs a row limit
            // closed during the solve, with the pair state at the first
            // and the last cut. Printed only with --trace-rows, so the
            // default text stays byte-equal.
            if extras {
                let mut sites: Vec<((u32, Port, Port), &crate::solve::RowLimitCutSite)> = sv
                    .stats
                    .row_limit_cut_sites
                    .iter()
                    .filter(|((fid, _, _), _)| *fid == i as u32)
                    .map(|(k, v)| (*k, v))
                    .collect();
                sites.sort_by(|a, b| {
                    let ta: u64 = a.1.arms.values().sum();
                    let tb: u64 = b.1.arms.values().sum();
                    tb.cmp(&ta).then_with(|| a.0.cmp(&b.0))
                });
                for ((_, ip, op), s) in sites.iter().take(200) {
                    let arms: Vec<String> =
                        s.arms.iter().map(|(k, v)| format!("{k}: {v}")).collect();
                    eprintln!(
                        "  row limit cut {ip:?} -> {op:?}: arms {{{}}} pair_exact {}/last {}, pair_base {}/last {}, facts {}/last {}",
                        arms.join(", "),
                        s.pair_exact,
                        s.last_pair_exact,
                        s.pair_base,
                        s.last_pair_base,
                        s.facts,
                        s.last_facts,
                    );
                }
            }
        }
    }
    if let Some(spec) = a.opt("trace-sink") {
        let (file, line) = spec.rsplit_once(':').unwrap_or((spec, "0"));
        crate::trace::trace_sink_report(prog, t, file, line.parse().unwrap_or(0));
    }
}

/// What the threads did, when more than one solved the program.
fn print_threads(sv: &Solver<MinSets>, threads: usize, solve_wall_ns: u64) {
    let c = sv.thread_counts;
    if c.solves > 0 {
        let [solve, idle, chain, held, paused] =
            [solve_wall_ns, c.idle_ns, c.chain_ns, c.held_ns, c.paused_ns]
                .map(|ns| ns as f64 / 1e9);
        eprintln!(
            "flow: {} threads: solved in {solve:.1} s (the longest chain of functions that wait for each other: {chain:.1} s), {idle:.1} s of all threads without work; {} components, {} stopped at an open callee, {} solved again ({} read an older result, {} saw another order of left-out sets, {} got a set without room)",
            threads, c.solves, c.stopped, c.not_taken, c.older, c.order, c.no_room
        );
        eprintln!(
            "flow: {} threads: at most about {} MB in results that waited, {} MB in the largest solve; {held:.1} s without memory for more results, {paused:.1} s in solves that waited for memory",
            threads, c.most_waiting >> 20, c.heaviest >> 20
        );
    }
}

/// What the solve guessed at remote sites and at calls of function values.
fn print_guess_census(sv: &Solver<MinSets>, fs: &[Finding]) {
    let prog = sv.prog;
    // The named-part reads that a `{}` fact would match if a part were a map
    // value at a constant key.
    eprintln!(
        "named-part reads refused for a {{}} fact: {}",
        crate::algebra::named_part_refused()
    );
    // The census of the remote sites (FACT_REMOTE_SITES): the sites the
    // manifest states remote, the typed default leaves that ran on them
    // (the `RemoteResult` guesses), and the findings whose every route
    // carries the `remote_result` mark.
    let remote_sites: usize = prog
        .funcs
        .iter()
        .map(|f| f.sites.iter().filter(|s| s.remote).count())
        .sum();
    eprintln!(
        "remote sites: {}; default leaves at remote sites: {}; findings with remote_result on every route: {}",
        remote_sites,
        sv.stats.remote_leaf_sites.len(),
        fs.iter().filter(|f| f.remote_result).count(),
    );
    // The census of the callback default: the calls of function values
    // that ran as the bodyless callback default (the `CallbackResult`
    // guesses, the `callback_result` mark), the findings whose every
    // route carries the mark, and the marked findings whose weight lost
    // guess sets to the collapse bound (the mark may hide a clean set).
    eprintln!(
        "callback-result guesses: {}; findings with callback_result on every route: {}; marked with a truncated weight: {}",
        sv.stats.callback_defaults,
        fs.iter().filter(|f| f.callback_result).count(),
        fs.iter()
            .filter(|f| (f.remote_result || f.callback_result) && f.guess_sets_truncated)
            .count()
    );
}

fn cmd_run(args: &[String]) -> Result<i32, String> {
    let switches = crate::settings::SWITCHES.iter().map(|s| s.name);
    let allowed: Vec<&str> = RUN_OPTIONS
        .iter()
        .chain(RUN_OPTIONS_FOR_WORK)
        .map(|o| o.0)
        .chain(switches)
        .collect();
    let a = Args::parse(args, &allowed)?;
    let settings = settings_of(&a)?;
    for needed in ["flow-ir", "rules", "out"] {
        a.need(needed)?;
    }
    let trace_options = TraceOptions::of(&a)?;
    let progress = a.number("progress")?;
    if let Some(f) = a.opt("refuted") {
        eprintln!("refuted steps and calls: {}", crate::refuted::load(f)?);
    }
    let start = Instant::now();
    engine::set_process_modes(&settings);
    let mut prog = engine::load_program(&a.flow_irs)?;
    let load_ns = start.elapsed().as_nanos() as u64;
    let t = Instant::now();
    let mut cat = engine::load_rules(&a.rules, &mut prog)?;
    let rules_ns = t.elapsed().as_nanos() as u64;
    let (mut mem0, mut prog0) = (0, 0);
    let solved = engine::solve(&mut prog, &mut cat, &settings, |prepared, sv| {
        prepared.lines().iter().for_each(|l| eprintln!("{l}"));
        if a.opt("limits").is_some() {
            let l = &sv.limits;
            eprintln!(
                "flow: limits changed by --limits: paths_per_node={} paths_per_pair={} rows_per_function={} open_ports_per_function={} opening_depth={} facts_per_static={}",
                l.paths_per_node, l.paths_per_pair, l.rows_per_function, l.open_ports_per_function, l.opening_depth, l.facts_per_static
            );
        }
        if let Some(seconds) = progress {
            eprintln!(
                "progress phase=load t={}s functions={}",
                start.elapsed().as_secs(),
                sv.prog.funcs.len()
            );
            sv.progress = Some(Progress::every(seconds));
        }
        set_trace(&a, sv)?;
        mem0 = mem_check_ns();
        prog0 = progress_spent(sv);
        Ok(())
    })?;
    let engine::Solved {
        solver: mut sv,
        times,
    } = solved;
    let (prog, cat) = (sv.prog, sv.cat);
    let (catalog_ns, setup_solver_ns, solve_wall_ns) =
        (rules_ns + times.prepare_ns, times.setup_ns, times.solve_ns);
    print_threads(&sv, settings.threads, solve_wall_ns);
    let mem1 = mem_check_ns();
    let prog1 = progress_spent(&sv);
    // The whole findings pass: the parts inside it report their own timers
    // (scan, global step, seeds, frame walk, routes); the difference is the
    // tail of the pass — the state the walk drops and the move of the
    // findings out of the dedup map — which gets its own phase.
    let t = Instant::now();
    let fs = sv.findings();
    let row_limit_on_findings = sv.row_limit_cuts_on_findings(&fs);
    let findings_wall_ns = t.elapsed().as_nanos() as u64;
    if let Some(f) = a.opt("answers") {
        let n = write_answers(prog, &sv, f)?;
        eprintln!("rows from a request to an answer: {n}");
    }
    if let Some(path) = a.opt("why-not") {
        let text = std::fs::read_to_string(path).map_err(|e| format!("--why-not {path}: {e}"))?;
        for line in crate::why_not::answers(prog, &sv.summaries, &crate::why_not::questions(&text)?)
        {
            println!("{line}");
        }
    }
    if let Some(t) = &sv.trace {
        print_trace(&a, &trace_options, &sv, t);
    }
    let mem2 = mem_check_ns();
    let prog2 = progress_spent(&sv);
    if sv.memory_stop.get() {
        eprintln!(
            "flow: stopped: the peak resident set size ({} MB) is over the limit of {} MB (--max-rss-mb; 0 = no limit). No findings were written.",
            peak_rss_bytes() >> 20,
            settings.max_rss_mb()
        );
        return Ok(EXIT_MEMORY);
    }
    let t = Instant::now();
    sv.stats.cut_findings = sv.cut_finding_kinds(&fs);
    sv.stats.glue_findings = sv.glue_finding_kinds(&fs);
    let convert_ns = t.elapsed().as_nanos() as u64;
    let (write_json_ns, write_file_ns, findings_bytes, writer_peak) =
        write_findings_json(a.need("out")?, prog, cat, &fs)?;
    if let Some(p) = a.opt("stats") {
        let run = run_stats::Run {
            solver: &sv,
            findings: &fs,
            row_limit_cuts: &row_limit_on_findings,
            threads: settings.threads,
            times: RunTimes {
                start,
                load_ns,
                catalog_ns,
                setup_solver_ns,
                solve_wall_ns,
                findings_wall_ns,
                convert_ns,
                write_json_ns,
                write_file_ns,
                checks_in_solve_ns: (mem1 - mem0) + (prog1 - prog0),
                checks_in_findings_ns: (mem2 - mem1) + (prog2 - prog1),
            },
            findings_bytes,
            writer_peak,
        };
        write_json(p, &run_stats::stats_of(&run))?;
    }
    print_guess_census(&sv, &fs);
    Ok(0)
}

/// The heap bytes of the writer form of the findings: the structures and
/// every string they hold.
fn json_finding_bytes(js: &[JFinding]) -> usize {
    fn vec_bytes<T>(v: &Vec<T>) -> usize {
        v.capacity() * std::mem::size_of::<T>()
    }
    fn str_bytes(s: &String) -> usize {
        s.len() + std::mem::size_of::<String>()
    }
    js.iter()
        .map(|f| {
            std::mem::size_of::<JFinding>()
                + str_bytes(&f.meet_function)
                + vec_bytes(&f.kinds)
                + f.kinds.iter().map(|k| k.len()).sum::<usize>()
                + vec_bytes(&f.guesses)
                + f.guesses.iter().map(|g| g.len()).sum::<usize>()
                + vec_bytes(&f.guess_callees)
                + f.guess_callees.iter().map(|g| g.len()).sum::<usize>()
                + vec_bytes(&f.guess_sets)
                + f.guess_sets
                    .iter()
                    .map(|g| vec_bytes(g) + g.iter().map(|t| t.len()).sum::<usize>())
                    .sum::<usize>()
                + vec_bytes(&f.guess_set_callees)
                + f.guess_set_callees
                    .iter()
                    .map(|g| vec_bytes(g) + g.iter().map(|t| t.len()).sum::<usize>())
                    .sum::<usize>()
                + vec_bytes(&f.route)
                + f.route
                    .iter()
                    .map(|h| {
                        std::mem::size_of::<JHop>()
                            + str_bytes(&h.function)
                            + str_bytes(&h.file)
                            + str_bytes(&h.text)
                            + str_bytes(&h.input)
                            + str_bytes(&h.output)
                            + str_bytes(&h.rule_kind)
                    })
                    .sum::<usize>()
        })
        .sum()
}

/// Parse a findings file in the version 2 or 3 form: the object with the
/// format, version and tables. A wrong format or version, or an index
/// outside its table, is an error.
fn parse_findings_v2(text: &str) -> Result<(Vec<JFinding>, u32), String> {
    let doc = parse_v2_doc(text)?;
    let v = doc.version;
    Ok((v2_to_v1_findings(&doc)?, v))
}

/// Parse a findings file. A legacy file is accepted: its header names a
/// prefix of the fields that the writer writes, and its records are
/// padded with the defaults of the fields it lacks — every finding of an
/// old file passed its class (the walk cut the rest), so `plain` and
/// `position_ok` default to true and `origin_fixed` to false; the
/// flow-row fields of an older file default to "not widened, not
/// covered"; the repo and key of the findings of the writer before those
/// fields are empty; the alternatives of a file of the writer before them
/// are empty.
pub fn parse_v2_doc(text: &str) -> Result<V2Doc, String> {
    let mut v: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let names: Vec<String> = v
        .get("finding_fields")
        .and_then(|x| x.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    // The reader knows the legacy headers by their length (the field lists
    // of the writer over time: 12 = before the label marks, 16 = before the
    // flow rows, 19 = before the sink callees, 20 = before the repo id and
    // the key, 22 = before the alternatives, 23 = before the
    // unreachable_call mark).
    let pad = matches!(names.len(), 12 | 16 | 19 | 20 | 22 | 23)
        && names[..] == FINDING_FIELDS[..names.len()][..];
    if pad {
        // The default of each field the records lack, by name. The v2 form
        // of `repo` and `key` is an index into the strings table; the
        // padded records name an empty string, appended when the table has
        // none.
        let empty_string_idx: serde_json::Value = {
            let arr: Vec<serde_json::Value> = v
                .get("strings")
                .and_then(|x| x.as_array())
                .cloned()
                .unwrap_or_default();
            match arr.iter().position(|s| s.as_str() == Some("")) {
                Some(i) => serde_json::json!(i as u32),
                None => {
                    let i = arr.len() as u32;
                    if let Some(a) = v.get_mut("strings").and_then(|x| x.as_array_mut()) {
                        a.push(serde_json::json!(""));
                    } else {
                        v["strings"] = serde_json::json!([serde_json::json!("")]);
                    }
                    serde_json::json!(i)
                }
            }
        };
        let default_of = |name: &str| -> serde_json::Value {
            match name {
                "plain" | "position_ok" => serde_json::json!(true),
                "origin_fixed" | "widened_only" | "unreachable_call" => {
                    serde_json::json!(false)
                }
                "covered_by" => serde_json::json!(Option::<u32>::None),
                "value_types" | "also_sources" | "sink_callees" | "alternatives"
                | "route_marks" => serde_json::json!(Vec::<u32>::new()),
                "repo" | "key" => empty_string_idx.clone(),
                other => panic!("no default for the finding field {other}"),
            }
        };
        let n = names.len();
        if let Some(fs) = v.get_mut("findings").and_then(|x| x.as_array_mut()) {
            for f in fs.iter_mut() {
                if let Some(rec) = f.as_array_mut() {
                    if rec.len() == n {
                        for name in FINDING_FIELDS[n..].iter() {
                            rec.push(default_of(name));
                        }
                    }
                }
            }
        }
        v["finding_fields"] = serde_json::json!(fields_of(&FINDING_FIELDS));
    }
    serde_json::from_value(v).map_err(|e| e.to_string())
}

/// `expand-findings --in <v2 file> --out <v1 file>`: write the version 1
/// form (the pretty array the writer produced before the string tables)
/// of the findings. This is the semantic check of the compact form and
/// the way any reader that only knows version 1 reads a version 2 file.
fn cmd_expand_findings(args: &[String]) -> Result<i32, String> {
    let a = Args::parse(args, &["in", "out"])?;
    let text = std::fs::read_to_string(a.need("in")?)
        .map_err(|e| format!("{}: {e}", a.need("in").unwrap_or("")))?;
    let doc = parse_v2_doc(&text)?;
    let fs = v2_to_v1_findings(&doc)?;
    let path = a.need("out")?;
    {
        let f = std::fs::File::create(path).map_err(|e| format!("{path}: {e}"))?;
        let mut w = std::io::BufWriter::with_capacity(1 << 20, f);
        serde_json::to_writer_pretty(&mut w, &fs).map_err(|e| e.to_string())?;
        use std::io::Write;
        w.write_all(b"\n").map_err(|e| format!("{path}: {e}"))?;
        w.flush().map_err(|e| format!("{path}: {e}"))?;
    }
    println!("expanded {} findings to {path}", fs.len());
    Ok(0)
}

fn cmd_check_routes(args: &[String]) -> Result<i32, String> {
    let a = Args::parse(args, &["flow-ir", "rules", "findings", "failures-out"])?;
    let text = std::fs::read_to_string(a.need("findings")?)
        .map_err(|e| format!("{}: {e}", a.need("findings").unwrap_or("")))?;
    let doc = parse_v2_doc(&text)?;
    crate::algebra::set_long_paths(doc.long_paths);
    let (mut prog, cat) = load_all(&a)?;
    if doc.folded_variables > 0 {
        crate::variables::fold_single_writes(&mut prog);
    }
    if doc.joined_copies > 0 {
        crate::one_body::join_copies(&mut prog, &cat.named_types());
    }
    if doc.own_captures {
        crate::captures::number(&mut prog);
    }
    let fs = v2_to_v1_findings(&doc)?;
    prog.checked_places = doc.checked_places;
    let r = check::check_routes(&prog, &cat, &fs);
    let t1 = r.failures.iter().filter(|f| f.tier == 1).count();
    let t2 = r.failures.iter().filter(|f| f.tier != 1).count();
    println!(
        "findings checked {}, hops checked {} (glue hops {}, hops checked loosely {}), failures {}",
        r.findings,
        r.hops,
        r.glue,
        r.loose,
        r.failures.len()
    );
    println!("failures: tier 1 {t1}, tier 2 {t2}");
    // the mark mismatches: a record claims, for a route, a mark that the
    // route alone does not give. Not a failure: the exit code stays.
    for l in &r.mark_mismatches {
        println!("{l}");
    }
    println!(
        "mark mismatches: {} (records {})",
        r.mark_mismatches.len(),
        r.mark_mismatch_records
    );
    if prog.checked_places {
        println!(
            "marks that come from a check, not from the route: {}",
            r.marks_of_checks
        );
    }
    if let Some(out) = a.opt("failures-out") {
        let mut text = String::new();
        for f in &r.failures {
            text.push_str(&format!("{}\t{}\t{}\n", f.index, f.tier, f.reason));
        }
        std::fs::write(out, text).map_err(|e| format!("{out}: {e}"))?;
    }
    for f in r.failures.iter().take(50) {
        println!("FAIL {f}");
    }
    // 0 when no failure; 2 when a tier 1 finding fails; 1 when only tier 2
    // findings fail.
    Ok(if r.failures.is_empty() {
        0
    } else if t1 > 0 {
        2
    } else {
        1
    })
}

const USAGE: &str = "usage: flow <command> [options]

  run              solve a program: facts and rules in, findings out (flow run --help)
  check-routes     check each route of a findings file against the facts:
                     --flow-ir DIR... --rules FILE... --findings FILE [--failures-out FILE]
                     exit code 0: no failure, 1: only tier 2 findings failed, 2: a tier 1 finding failed
  select           write the findings that a profile keeps:
                     --in FINDINGS --profile default|guessed|all|NAME --rules FILE... --out FILE
  expand-findings  write a findings file without its string tables:
                     --in FINDINGS --out FILE";

/// Run the command line. Returns the exit code.
pub fn run(args: Vec<String>) -> i32 {
    let is_help = |a: &String| a == "--help" || a == "-h";
    let Some(cmd) = args.first() else {
        eprintln!("{USAGE}");
        return 2;
    };
    let rest = &args[1..];
    if is_help(cmd) || rest.iter().any(is_help) {
        println!(
            "{}",
            if cmd == "run" {
                run_help()
            } else {
                USAGE.to_string()
            }
        );
        return 0;
    }
    let res = match cmd.as_str() {
        "run" => cmd_run(rest),
        "check-routes" => cmd_check_routes(rest),
        "select" => cmd_select(rest),
        "expand-findings" => cmd_expand_findings(rest),
        _ => Err(format!("unknown command {cmd}\n{USAGE}")),
    };
    match res {
        Ok(c) => c,
        Err(e) => {
            eprintln!("flow: {e}");
            2
        }
    }
}

#[cfg(test)]
mod v2_round_trip {
    use super::*;

    /// Every string field of a finding holds its own name, found in no other
    /// field: the version 2 writer must intern each one (a missing one panics
    /// at the table lookup) and the reader must give the same finding back.
    /// The destructuring names every field: a new field of `JFinding` does not
    /// compile here until this test covers it.
    #[test]
    fn every_string_field_survives_the_v2_round_trip() {
        let hop = JHop {
            depth: 0,
            kind: "hop-kind".into(),
            function: "hop-function".into(),
            fid: 0,
            iid: "hop-repo\u{1}hop-iid".into(),
            file: "hop-file.go".into(),
            line: 7,
            text: "hop-text".into(),
            step: Some(1),
            site: Some(2),
            callee: None,
            callee_name: Some("hop-repo\u{1}hop-callee-iid".into()),
            input: "hop-input".into(),
            output: "hop-output".into(),
            path: "hop-path".into(),
            rule_kind: "hop-rule-kind".into(),
            rule_index: 5,
            arg: 1,
            result: 0,
        };
        let f = JFinding {
            source: JSource {
                rule: "source-rule".into(),
                file: "source-file.go".into(),
                line: 1,
                function: "source-function".into(),
            },
            sink: JSink {
                rule: "sink-rule".into(),
                class: "sink-class".into(),
                file: "sink-file.go".into(),
                line: 2,
                function: "sink-function".into(),
                arg: 1,
            },
            kinds: vec!["kind-a".into()],
            meet_function: "meet-function".into(),
            tier: 2,
            guesses: vec!["guess-a".into()],
            guess_callees: vec!["guess-callee-a".into()],
            guess_sets: vec![vec!["guess-set-a".into()]],
            guess_sets_truncated: true,
            reached_from_entry: true,
            plain: true,
            value_types: vec!["value-type-a".into()],
            position_ok: true,
            origin_fixed: true,
            unreachable_call: true,
            route_marks: vec!["callback_result".into()],
            guess_set_callees: vec![vec!["guess-set-callee-a".into()]],
            sink_callees: vec!["sink-callee-a".into(), "sink-callee-b".into()],
            widened_only: true,
            covered_by: Some(0),
            also_sources: vec![0],
            route: vec![hop.clone()],
            repo: "finding-repo".into(),
            key: "finding-repo|source-rule|source-file.go|1|source-function|0|sink-rule|sink-class|sink-file.go|2|sink-function|1".into(),
            alternatives: vec![JAlt {
                tier: 1,
                route: vec![hop],
                guesses: vec!["alt-guess-a".into()],
                guess_callees: vec!["alt-guess-callee-a".into()],
                guess_sets: vec![vec!["alt-guess-set-a".into()]],
                guess_sets_truncated: false,
                guess_set_callees: vec![vec!["alt-guess-set-callee-a".into()]],
                reached_from_entry: false,
                plain: false,
                value_types: vec!["alt-value-type-a".into()],
                position_ok: false,
                origin_fixed: true,
                unreachable_call: true,
                widened_only: true,
                route_marks: vec!["remote_result".into()],
            }],
        };
        let JFinding {
            source: _,
            sink: _,
            kinds: _,
            meet_function: _,
            tier: _,
            guesses: _,
            guess_callees: _,
            guess_sets: _,
            guess_sets_truncated: _,
            reached_from_entry: _,
            plain: _,
            value_types: _,
            position_ok: _,
            origin_fixed: _,
            unreachable_call: _,
            guess_set_callees: _,
            sink_callees: _,
            widened_only: _,
            covered_by: _,
            also_sources: _,
            route: _,
            repo: _,
            key: _,
            alternatives: _,
            route_marks: _,
        } = &f;
        let text = findings_v2_text(vec![f.clone()]).expect("v2 writes");
        let (back, version) = parse_findings_v2(&text).expect("v2 reads");
        assert_eq!(version, FINDINGS_VERSION);
        assert_eq!(back, vec![f]);
    }
}
