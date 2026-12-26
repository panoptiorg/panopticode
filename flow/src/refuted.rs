//! Steps, calls, sources and sinks that an answer refuted (`run --refuted FILE`). The solver adds nothing for them, so a flow
//! stays only when another way proves it. A place with "cause":"conversion" is no cut: the value goes on with the label
//! `converted`, and each sink class says in its `barrier_types` if a converted value counts. One JSON object per line:
//!   {"iid": F, "step": N}                                   a step of the body of F
//!   {"iid": F, "site": N, "callee": S, "in": P, "out": Q}   what S moves from port P to port Q, at one call site
//!   {"callee": S, "in": P, "out": Q}                        the same at every call of S
//!   {"sink": S, "arg": N}                                   an argument of a sink that cannot hold request data
//!   {"iid": F, "site": N, "arg": A}                         the same at one call site
//!   {"iid": F, "site": N, "source": true}                   a source call that gives no request data

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::RwLock;

type Move = (String, String, String);

/// What an answer does to a move: nothing passes, or the value passes as a converted one.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Effect {
    Converted,
    Cut,
}

#[derive(Default)]
pub struct Refuted {
    steps: HashMap<(String, u32), Effect>,
    calls: HashMap<(String, u32), Vec<(Move, Effect)>>,
    callees: HashMap<Move, Effect>,
    sinks: HashSet<(String, u32)>,
    sink_sites: HashSet<(String, u32, u32)>,
    sources: HashSet<(String, u32)>,
}

static R: RwLock<Option<Refuted>> = RwLock::new(None);
/// Are there answers? Each step and each call asks, and most runs have none:
/// they need no lock.
static LOADED: AtomicBool = AtomicBool::new(false);

fn set(answers: Option<Refuted>) {
    let mut r = R.write().unwrap();
    LOADED.store(answers.is_some(), Ordering::Release);
    *r = answers;
}

/// Asks the answers; `None` without answers.
fn ask<T>(what: impl FnOnce(&Refuted) -> T) -> Option<T> {
    if !LOADED.load(Ordering::Acquire) {
        return None;
    }
    R.read().unwrap().as_ref().map(what)
}

/// Forget all answers.
pub fn clear() {
    set(None);
}

pub fn load(path: &str) -> Result<usize, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let mut r = Refuted::default();
    let mut n = 0;
    for (ln, line) in text
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
    {
        let v: serde_json::Value =
            serde_json::from_str(line).map_err(|e| format!("{path}:{}: {e}", ln + 1))?;
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_string);
        let u = |k: &str| v.get(k).and_then(|x| x.as_u64()).map(|x| x as u32);
        let e = if s("cause").as_deref() == Some("conversion") {
            Effect::Converted
        } else {
            Effect::Cut
        };
        n += 1;
        match (
            s("iid"),
            u("step"),
            u("site"),
            s("callee"),
            s("sink"),
            u("arg"),
        ) {
            (Some(f), Some(st), ..) => {
                let x = r.steps.entry((f, st)).or_insert(e);
                *x = (*x).max(e);
            }
            (Some(f), None, Some(si), Some(c), ..) => {
                let m = (c, s("in").unwrap_or_default(), s("out").unwrap_or_default());
                r.calls.entry((f, si)).or_default().push((m, e));
            }
            (Some(f), None, Some(si), None, None, Some(a)) => {
                r.sink_sites.insert((f, si, a));
            }
            (Some(f), None, Some(si), None, None, None) => {
                r.sources.insert((f, si));
            }
            (None, None, None, Some(c), None, _) => {
                let m = (c, s("in").unwrap_or_default(), s("out").unwrap_or_default());
                let x = r.callees.entry(m).or_insert(e);
                *x = (*x).max(e);
            }
            (None, None, None, None, Some(k), Some(a)) => {
                r.sinks.insert((k, a));
            }
            _ => return Err(format!("{path}:{}: not a known form", ln + 1)),
        }
    }
    set(Some(r));
    Ok(n)
}

pub fn step(iid: &str, step: u32) -> Option<Effect> {
    ask(|r| {
        if r.steps.is_empty() {
            None
        } else {
            r.steps.get(&(iid.to_string(), step)).copied()
        }
    })?
}

/// The moves of `callee` that an answer changed at this site (or at every call).
pub fn moves(iid: &str, site: u32, callee: &str) -> Vec<(String, String, Effect)> {
    ask(|r| {
        let at = r.calls.get(&(iid.to_string(), site)).into_iter().flatten();
        at.map(|(m, e)| (m, e))
            .chain(r.callees.iter())
            .filter(|(m, _)| m.0 == callee)
            .map(|(m, e)| (m.1.clone(), m.2.clone(), *e))
            .collect()
    })
    .unwrap_or_default()
}

pub fn sink(callee: &str, iid: &str, site: u32, arg: u32) -> bool {
    ask(|r| {
        r.sinks.contains(&(callee.to_string(), arg))
            || r.sink_sites.contains(&(iid.to_string(), site, arg))
    })
    .unwrap_or(false)
}

pub fn source(iid: &str, site: u32) -> bool {
    ask(|r| r.sources.contains(&(iid.to_string(), site))).unwrap_or(false)
}
