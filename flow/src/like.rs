//! Calls of unknown functions that look like a known one (`[[like]]` of the
//! catalog).
//!
//! Many programs send a request through an interface of their own:
//!
//! ```go
//! type Doer interface { Do(*http.Request) (*http.Response, error) }
//! ```
//!
//! The types say what the call does. A row names the type of one parameter
//! and of the first result, and the function whose rows count for the call.
//! The rows of that function are copied for each position that the argument
//! has at a call of the program, and the call site gets the name of its copy.

use crate::catalog::{pattern_matches, Catalog, Keyed, Place, Slot};
use crate::ir::{Callee, Candidate, Func, Program};
use crate::load::norm_type;
use crate::proto::Dispatch;
use serde::Deserialize;
use std::collections::BTreeSet;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Like {
    /// The type of exactly one parameter.
    pub takes: String,
    /// The type of the first result.
    pub gives: String,
    /// The function whose sinks, summaries and barriers count.
    pub callee: String,
    /// The position of the `takes` argument in the rows of `callee`.
    pub arg: u32,
    /// Functions that are not like `callee`: a name, or its start with `*` at
    /// the end, or its end with `*` in front.
    #[serde(default)]
    pub except: Vec<String>,
}

impl Like {
    /// The position of the `takes` argument, when the types of the call fit.
    fn position(&self, prog: &Program, f: &Func, site: usize) -> Option<u32> {
        let s = &f.flow.sites[site];
        if s.dispatch() == Dispatch::FuncValue {
            return None;
        }
        // the loader keeps the type names without the star of a pointer
        let is = |node: u32, name: &str| {
            norm_type(&prog.types[f.flow.nodes[node as usize].r#type as usize]) == norm_type(name)
        };
        if !s.results.first().is_some_and(|&r| is(r, &self.gives)) {
            return None;
        }
        let mut fits =
            (s.has_receiver as usize..s.args.len()).filter(|&i| is(s.args[i], &self.takes));
        let first = fits.next()?;
        fits.next().is_none().then_some(first as u32)
    }

    fn leaves_out(&self, name: &str) -> bool {
        self.except.iter().any(|e| match e.strip_prefix('*') {
            Some(end) => name.ends_with(end),
            None => pattern_matches(e, name),
        })
    }

    /// The name of the copy of the rows for an argument at `position`.
    fn copy_name(&self, position: u32) -> String {
        format!("like {} at argument {position}", self.callee)
    }

    /// A place of a row of `callee`, for an argument at `position`. `None`:
    /// the row reads another argument, and nobody knows its place in the call.
    fn moved(&self, place: &Place, position: u32) -> Option<Place> {
        let at = |n: u32| (n == self.arg).then_some(position);
        let slot = match place.slot {
            Slot::Arg(n) => Slot::Arg(at(n)?),
            Slot::ArgOut(n) => Slot::ArgOut(at(n)?),
            Slot::Return(j) => Slot::Return(j),
            Slot::CallParam(n, k) => Slot::CallParam(at(n)?, k),
            Slot::CallReturn(n, k) => Slot::CallReturn(at(n)?, k),
        };
        let moved = |keyed: &[Keyed]| {
            let one = |k: &Keyed| {
                Some(Keyed {
                    arg: at(k.arg)?,
                    ..*k
                })
            };
            keyed.iter().map(one).collect::<Option<Vec<_>>>()
        };
        Some(Place {
            slot,
            keyed: moved(&place.keyed)?,
            func_keyed: moved(&place.func_keyed)?,
            ..place.clone()
        })
    }
}

/// Copies the rows of the known functions for each position that a call of the
/// program needs. It runs before the catalog makes its index. The program with
/// the same facts always gets the same rows, so the checker reads the numbers
/// of the solver.
pub fn copy_rows(prog: &Program, cat: &mut Catalog) -> Result<(), String> {
    for like in cat.likes.clone() {
        let of = |callee: &str| pattern_matches(callee, &like.callee);
        let sinks: Vec<_> = cat
            .sinks
            .iter()
            .filter(|r| r.field.is_none() && of(&r.callee))
            .cloned()
            .collect();
        let summaries: Vec<_> = cat
            .summaries
            .iter()
            .filter(|r| of(&r.callee))
            .cloned()
            .collect();
        let barriers: Vec<_> = cat
            .barriers
            .iter()
            .filter(|r| of(&r.callee))
            .cloned()
            .collect();
        if sinks.is_empty() && summaries.is_empty() {
            return Err(format!(
                "like row: no sink or summary row names {}",
                like.callee
            ));
        }
        let mut positions = BTreeSet::new();
        for f in &prog.funcs {
            positions.extend((0..f.flow.sites.len()).filter_map(|s| like.position(prog, f, s)));
        }
        for position in positions {
            let callee = like.copy_name(position);
            for r in sinks.iter().filter(|r| r.arg == like.arg) {
                cat.sinks.push(crate::catalog::Sink {
                    callee: callee.clone(),
                    arg: position,
                    ..r.clone()
                });
            }
            for r in &summaries {
                let (Some(from), Some(to)) =
                    (like.moved(&r.from, position), like.moved(&r.to, position))
                else {
                    continue;
                };
                cat.summaries.push(crate::catalog::Summary {
                    callee: callee.clone(),
                    from,
                    to,
                    ..r.clone()
                });
            }
            for r in &barriers {
                let Some(out) = like.moved(&r.out, position) else {
                    continue;
                };
                cat.barriers.push(crate::catalog::Barrier {
                    callee: callee.clone(),
                    out,
                    ..r.clone()
                });
            }
        }
    }
    Ok(())
}

/// The name of a row for the reader: the callee of the row, and for a copy the
/// function that the call site `gsite` names.
pub fn row_name<'a>(prog: &'a Program, callee: &'a str, gsite: u32) -> &'a str {
    let (fi, si) = prog.site_of_gid(gsite);
    let site = &prog.funcs[fi as usize].sites[si as usize];
    if site.like.as_deref() != Some(callee) {
        return callee;
    }
    let target = site.candidates.first().map(|c| prog.callee_name(c.callee));
    site.interface_method
        .as_deref()
        .or(target)
        .unwrap_or(callee)
}

/// Gives each call that fits a `[[like]]` row the name of its rows. A call with
/// a known target stays as it is: a function with code, or one that a row
/// models. It runs after the steps that find targets for interface calls.
/// Returns the number of calls.
pub fn mark_calls(prog: &mut Program, cat: &Catalog) -> u64 {
    let mut todo: Vec<(usize, usize, String)> = Vec::new();
    for (fi, f) in prog.funcs.iter().enumerate() {
        for (si, site) in f.sites.iter().enumerate() {
            let found = cat
                .likes
                .iter()
                .find_map(|l| Some((l, l.position(prog, f, si)?)));
            let Some((like, position)) = found.filter(|_| site.like.is_none()) else {
                continue;
            };
            let known = |c: &Candidate| {
                let has_code =
                    matches!(c.callee, Callee::Func(g) if prog.funcs[g as usize].has_body());
                has_code || cat.models(prog.callee_name(c.callee))
            };
            let targets = site.candidates.iter().map(|c| prog.callee_name(c.callee));
            let mut names = targets.chain(site.interface_method.as_deref());
            if site.candidates.iter().any(known)
                || site
                    .interface_method
                    .as_deref()
                    .is_some_and(|m| cat.models(m))
                || names.any(|n| like.leaves_out(n))
            {
                continue;
            }
            todo.push((fi, si, like.copy_name(position)));
        }
    }
    let n = todo.len() as u64;
    name_values(prog, cat);
    mark_methods(prog, cat);
    for (fi, si, name) in todo {
        let site = &prog.funcs[fi].sites[si];
        // no type of the program is a target of the closed call: the rows need a callee to apply to
        let alone = site
            .interface_method
            .clone()
            .filter(|_| site.candidates.is_empty());
        let callee = alone.map(|m| prog.extern_callee(&m));
        let site = &mut prog.funcs[fi].sites[si];
        if let Some(callee) = callee {
            site.candidates.push(Candidate {
                callee,
                recv_type: 0,
            });
            site.row_only = true;
            site.unreachable = true;
        }
        site.like = Some(name);
    }
    n
}

/// A function value that a library made, called under a name that a rule has, is
/// a library function like any other.
fn name_values(prog: &mut Program, cat: &Catalog) {
    for fi in 0..prog.funcs.len() {
        for si in 0..prog.funcs[fi].sites.len() {
            let name = prog.funcs[fi].sites[si].value_name.take();
            let Some(name) = name.filter(|n| cat.models(n)) else {
                continue;
            };
            let callee = prog.extern_callee(&name);
            let f = &mut prog.funcs[fi];
            f.flow.sites[si].set_dispatch(Dispatch::Static);
            f.flow.sites[si].func_value = 0;
            f.sites[si].candidates = vec![Candidate {
                callee,
                recv_type: 0,
            }];
        }
    }
}

/// More rows for the call of a method of a library:
/// - `http.ClientRequest.write`, for a method that the type of the object takes
///   from another type (`stream.Writable.write`);
/// - `?.trim`, a method by its name alone, when the facts know no type of the
///   object and no row names the function.
fn mark_methods(prog: &mut Program, cat: &Catalog) {
    let mut todo: Vec<(usize, usize, String)> = Vec::new();
    for (fi, f) in prog.funcs.iter().enumerate() {
        for (si, site) in f.sites.iter().enumerate() {
            let call = &f.flow.sites[si];
            let [target] = &site.candidates[..] else {
                continue;
            };
            let Some(&object) = call.args.first().filter(|_| call.has_receiver) else {
                continue;
            };
            if matches!(target.callee, Callee::Func(g) if prog.funcs[g as usize].has_body()) {
                continue;
            }
            let name = prog.callee_name(target.callee);
            // the address of a request has points too: `stream.Writable.write to http:GET /a at shop.example`
            let function = crate::contract::split(name).0;
            let Some((owner, method)) = function.rsplit_once('.') else {
                continue;
            };
            let known = f.flow.nodes[object as usize].r#type;
            let of = if known == 0 {
                "?"
            } else {
                &prog.types[known as usize]
            };
            let row = format!("{of}.{method}");
            if of != owner && (known != 0 || !cat.names_callee(name)) && cat.names_callee(&row) {
                todo.push((fi, si, row));
            }
        }
    }
    for (fi, si, row) in todo {
        prog.funcs[fi].sites[si].like.get_or_insert(row);
    }
}
