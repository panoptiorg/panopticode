//! Targets for interface calls that the call graph could not resolve.
//!
//! A frontend finds the targets of an interface call by the flow of values.
//! Some programs hide this flow: a container builds the objects by
//! reflection, or a registry holds factories. Then an interface call of the
//! program's own code has no target, and the typed default says "every
//! argument reaches the result" — a guess that is wide where the real body is
//! narrow, and that hides every sink inside the real body.
//!
//! The value still has a type. The interface belongs to the program, so the
//! type that implements it does too. This step gives such a call the methods
//! of the types that
//!   1. have every method that the program calls on this interface,
//!   2. have this method with the same parameters,
//!   3. are made somewhere in the program by a function that the program
//!      refers to (a constructor that nobody names makes nothing; this leaves
//!      out the test doubles).
//! One such type: the call has one target, and it is no guess. More than one:
//! each target carries the dispatch guess, as for every open call. A call
//! with more than `most` targets keeps the default, except when the method
//! has few calls: up to `total` targets in all its calls together.
//!
//! A narrow interface over a library (`Query(...) (pgx.Rows, error)`) has no
//! type of the program behind it, but its result names the library. Then the
//! call gets the method of the same name that the catalog has for a type of
//! this library.
//!
//! The step goes from the entries and from `main` along the calls, fills each
//! call without a target that it meets, and goes on into the new targets. A
//! call that nothing reaches stays as it is.

use crate::catalog::Catalog;
use crate::ir::{Callee, Candidate, Program};
use crate::proto::NodeKind;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Default, Debug, Clone)]
pub struct Census {
    /// Interface methods without a target in reached code, and the call sites
    /// of them.
    pub methods: u64,
    pub sites: u64,
    /// The sites by the number of types found.
    pub one: u64,
    pub several: u64,
    pub none: u64,
    pub over: u64,
    /// The sites that got a method of a library.
    pub library: u64,
    /// "(interface).method: n" for the report.
    pub lines: Vec<String>,
}

/// "(*pkg.T[int]).M" -> ("pkg.T", "M"). None for a function that is no
/// declared method (a closure, a wrapper, a plain function).
fn method_of(name: &str) -> Option<(String, &str)> {
    if !name.starts_with('(') || name.contains('$') {
        return None;
    }
    let i = name.rfind(").")?;
    let t = name[1..i].trim_start_matches('*');
    let t = t.split('[').next().unwrap_or(t);
    let m = &name[i + 2..];
    if m.is_empty() || m.contains('.') {
        return None;
    }
    Some((t.to_string(), m))
}

/// The module of a type or a function: the first three parts of its package
/// path (host, group, repository).
fn module_of(name: &str) -> String {
    let n = name.trim_start_matches(['(', '*']);
    n.split('/').take(3).collect::<Vec<_>>().join("/")
}

/// The library that a type comes from: its module, or its package for a
/// type of the standard library. None for a basic type.
/// "*github.com/jackc/pgx/v5/pgconn.CommandTag" -> "github.com/jackc/pgx/v5".
fn library_of(ty: &str) -> Option<String> {
    let t = ty.trim_start_matches(['(', '*', '[', ']']);
    let t = t.split('[').next().unwrap_or(t);
    let (package, _) = t.rsplit_once('.')?;
    let parts: Vec<&str> = package.split('/').collect();
    if !parts[0].contains('.') {
        return Some(package.to_string());
    }
    let version =
        |p: &&str| p.len() > 1 && p.starts_with('v') && p[1..].bytes().all(|b| b.is_ascii_digit());
    let n = if parts.get(3).is_some_and(version) {
        4
    } else {
        3
    };
    Some(parts[..n.min(parts.len())].join("/"))
}

/// The methods that the catalog names, by library and method name:
/// (library, method) -> the full name of the callee.
fn library_methods(cat: &Catalog) -> BTreeMap<(String, String), String> {
    let mut out = BTreeMap::new();
    let names = (cat.neutrals.iter().map(|x| &x.callee))
        .chain(cat.summaries.iter().map(|x| &x.callee))
        .chain(cat.sinks.iter().map(|x| &x.callee))
        .chain(cat.sources.iter().map(|x| &x.callee));
    for name in names {
        if let (Some((t, m)), false) = (method_of(name), name.ends_with('*')) {
            if let Some(lib) = library_of(&t) {
                out.entry((lib, m.to_string()))
                    .or_insert_with(|| name.clone());
            }
        }
    }
    out
}

/// The found methods as the targets of a call.
fn open_targets(found: Vec<(String, u32)>) -> Vec<Candidate> {
    found
        .into_iter()
        .map(|(_, g)| Candidate {
            callee: Callee::Func(g),
            recv_type: 0,
        })
        .collect()
}

pub fn add_implementers(prog: &mut Program, cat: &Catalog, most: usize, total: usize) -> Census {
    let mut census = Census::default();
    // the methods of each type, and the modules that the program has bodies of
    let mut methods: BTreeMap<String, BTreeMap<String, u32>> = BTreeMap::new();
    let mut own: HashSet<String> = HashSet::new();
    let mut by_iid: HashMap<String, u32> = HashMap::new();
    for (i, f) in prog.funcs.iter().enumerate() {
        by_iid.insert(f.iid.clone(), i as u32);
        if !f.has_body() {
            continue;
        }
        if f.name.matches('/').count() >= 3 {
            own.insert(module_of(&f.name));
        }
        if let Some((t, m)) = method_of(&f.name) {
            methods
                .entry(t)
                .or_default()
                .entry(m.to_string())
                .or_insert(i as u32);
        }
    }
    // the functions that the program refers to: called, passed as a value, or
    // entered from outside
    let mut named: HashSet<u32> = HashSet::new();
    for (i, f) in prog.funcs.iter().enumerate() {
        if !f.endpoints.is_empty() || f.name.ends_with(".main") || f.name.ends_with(".init") {
            named.insert(i as u32);
        }
        for s in &f.sites {
            for c in &s.candidates {
                if let Callee::Func(g) = c.callee {
                    if g != i as u32 {
                        named.insert(g);
                    }
                }
            }
        }
        for n in &f.flow.nodes {
            if n.kind() == NodeKind::NodeFuncRef {
                if let Some(&g) = by_iid.get(&n.func) {
                    named.insert(g);
                }
            }
        }
    }
    // the types that a named function (no method of the type itself) handles
    // as a value of its own: made there, or got from a call
    let mut live: HashSet<String> = HashSet::new();
    for &i in &named {
        let f = &prog.funcs[i as usize];
        let self_type = method_of(f.name.split('$').next().unwrap_or("")).map(|x| x.0);
        for n in &f.flow.nodes {
            if n.r#type == 0 || matches!(n.kind(), NodeKind::NodeParam | NodeKind::NodeReceiver) {
                continue;
            }
            let t = prog.types[n.r#type as usize].trim_start_matches('*');
            let t = t.split('[').next().unwrap_or(t);
            if self_type.as_deref() != Some(t) && methods.contains_key(t) {
                live.insert(t.to_string());
            }
        }
    }
    // what the program calls on each interface
    let mut called: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for f in &prog.funcs {
        for s in &f.sites {
            if let Some((t, m)) = s.interface_method.as_deref().and_then(method_of) {
                called.entry(t).or_default().insert(m.to_string());
            }
        }
    }
    let library = library_methods(cat);
    let targets_of =
        |prog: &Program, fi: u32, si: usize| -> Option<(String, String, Vec<(String, u32)>)> {
            let f = &prog.funcs[fi as usize];
            let s = &f.sites[si];
            let name = s.interface_method.as_ref()?;
            let (t, m) = method_of(name)?;
            let hole = !s.closed
                && !s.remote
                && !s.candidates.is_empty()
                && s.candidates.iter().all(|c| {
                    matches!(c.callee, Callee::Extern(_))
                        && prog.callee_name(c.callee) == name.as_str()
                });
            if !hole || !own.contains(&module_of(&t)) || cat.models(name) {
                return None;
            }
            let site = &f.flow.sites[si];
            let args = &site.args[(site.has_receiver as usize).min(site.args.len())..];
            let want: Vec<u32> = args
                .iter()
                .map(|&a| f.flow.nodes[a as usize].r#type)
                .collect();
            let mut found = Vec::new();
            for (ty, ms) in &methods {
                let Some(&g) = ms.get(m) else { continue };
                if !live.contains(ty) || !called[&t].iter().all(|x| ms.contains_key(x)) {
                    continue;
                }
                let g_f = &prog.funcs[g as usize];
                let fits = g_f.ndecl as usize <= want.len()
                    && g_f.flow.nodes.iter().all(|n| {
                        n.kind() != NodeKind::NodeParam
                            || n.index as usize >= want.len()
                            || n.r#type == 0
                            || want[n.index as usize] == 0
                            || n.r#type == want[n.index as usize]
                    });
                if fits {
                    found.push((ty.clone(), g));
                }
            }
            Some((t, m.to_string(), found))
        };
    let mut seen = vec![false; prog.funcs.len()];
    let mut todo: Vec<u32> = Vec::new();
    for (i, f) in prog.funcs.iter().enumerate() {
        if !f.endpoints.is_empty() || f.name.ends_with(".main") || f.name.ends_with(".init") {
            seen[i] = true;
            todo.push(i as u32);
        }
    }
    let mut report: BTreeMap<String, (u64, Vec<String>)> = BTreeMap::new();
    // the calls of the methods with more than `most` types, and the methods
    // that got their targets because they have few calls
    let mut later: BTreeMap<String, Vec<(u32, usize)>> = BTreeMap::new();
    let mut granted: HashSet<String> = HashSet::new();
    loop {
        let Some(fi) = todo.pop() else {
            // every function that is reached so far is read, so the calls of a
            // waiting method are known
            let few = later
                .iter()
                .find(|(name, calls)| calls.len() * report[*name].1.len() <= total)
                .map(|(name, _)| name.clone());
            let Some(name) = few else { break };
            for (fi, si) in later.remove(&name).unwrap_or_default() {
                let Some((_, _, found)) = targets_of(prog, fi, si) else {
                    continue;
                };
                census.several += 1;
                for &(_, g) in &found {
                    if !seen[g as usize] {
                        seen[g as usize] = true;
                        todo.push(g);
                    }
                }
                prog.funcs[fi as usize].sites[si].candidates = open_targets(found);
            }
            granted.insert(name);
            continue;
        };
        for si in 0..prog.funcs[fi as usize].sites.len() {
            let Some((t, m, found)) = targets_of(prog, fi, si) else {
                continue;
            };
            census.sites += 1;
            let name = format!("({t}).{m}");
            let e = report.entry(name.clone()).or_default();
            e.0 += 1;
            e.1 = found
                .iter()
                .map(|x| x.0.rsplit('/').next().unwrap_or("").to_string())
                .collect();
            if found.is_empty() {
                let f = &prog.funcs[fi as usize];
                let results = &f.flow.sites[si].results;
                let twin = results
                    .iter()
                    .filter_map(|&r| {
                        library_of(&prog.types[f.flow.nodes[r as usize].r#type as usize])
                    })
                    .find_map(|lib| library.get(&(lib, m.clone())).cloned());
                if let Some(name) = twin {
                    census.library += 1;
                    e.1 = vec![name.clone()];
                    let callee = prog.extern_callee(&name);
                    prog.funcs[fi as usize].sites[si].candidates = vec![Candidate {
                        callee,
                        recv_type: 0,
                    }];
                    continue;
                }
            }
            match found.len() {
                0 => census.none += 1,
                n if n > most && !granted.contains(&name) => {
                    later.entry(name).or_default().push((fi, si))
                }
                n => {
                    if n == 1 {
                        census.one += 1;
                    } else {
                        census.several += 1;
                    }
                    prog.funcs[fi as usize].sites[si].candidates = open_targets(found);
                }
            }
        }
        let f = &prog.funcs[fi as usize];
        let calls = f
            .sites
            .iter()
            .flat_map(|s| &s.candidates)
            .filter_map(|c| match c.callee {
                Callee::Func(g) => Some(g),
                _ => None,
            });
        let values = f
            .flow
            .nodes
            .iter()
            .filter(|n| n.kind() == NodeKind::NodeFuncRef)
            .filter_map(|n| by_iid.get(&n.func).copied());
        for g in calls.chain(values).collect::<Vec<_>>() {
            if !seen[g as usize] {
                seen[g as usize] = true;
                todo.push(g);
            }
        }
    }
    census.over = later.values().map(|calls| calls.len() as u64).sum();
    census.methods = report.len() as u64;
    census.lines = report
        .into_iter()
        .map(|(k, (sites, tys))| {
            format!(
                "{k}: {sites} sites, {} types {}",
                tys.len(),
                tys.iter().take(4).cloned().collect::<Vec<_>>().join(" ")
            )
        })
        .collect();
    census
}
