//! One summary for functions with the same code.
//!
//! A frontend can write one function of the source text more than once: for
//! each list of type arguments, and for each kind of caller. Two copies that
//! make the same steps and call the same functions have the same summary,
//! and the solver needs one of them. `join_copies` keeps the first copy; the
//! calls and the function values of the program name it.
//!
//! Which copies call the same functions? The calls can go in a circle, so
//! all copies with equal steps start in one set. A set is split while two
//! members call functions of different sets (the minimization of an
//! automaton). The copies that stay together are equal at each depth of the
//! calls.

use crate::algebra::{Content, ContentKind};
use crate::ir::{content_of, proto_content, Callee, Candidate, Func, Program};
use crate::proto::{BodyState, FlowFunction, NodeKind};
use prost::Message as _;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// What `join_copies` did.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Joined {
    /// The sets with more than one copy.
    pub sets: usize,
    /// The functions that another copy stands for now.
    pub copies: usize,
}

/// See the module. `named`: the types that the catalog names. Copies that
/// differ in such a type stay apart.
pub fn join_copies(prog: &mut Program, named: &BTreeSet<String>) -> Joined {
    let copies = copies_of_one_place(prog);
    let calls: HashMap<u32, Vec<Vec<Candidate>>> = copies
        .iter()
        .map(|&f| (f, called(&prog.funcs[f as usize])))
        .collect();
    let first_of = equal_copies(prog, named, &copies, &calls);

    let mut members: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for &f in copies.iter().filter(|&&f| first_of[f as usize] != f) {
        members.entry(first_of[f as usize]).or_default().push(f);
    }
    let own_zero = prog.constant("{}");
    for (first, others) in &members {
        let mut kept = prog.funcs[*first as usize].clone();
        for (site, to) in kept.sites.iter_mut().zip(&calls[first]) {
            if site.candidates.len() != to.len() {
                site.candidates = to
                    .iter()
                    .map(|c| Candidate {
                        callee: c.callee,
                        recv_type: 0,
                    })
                    .collect();
            }
        }
        for g in others {
            let other = &prog.funcs[*g as usize];
            for (n, m) in kept.flow.nodes.iter_mut().zip(&other.flow.nodes) {
                // a type on which the copies do not agree is not known
                n.r#type = if n.r#type == m.r#type { n.r#type } else { 0 };
                n.const_text = if n.const_text == m.const_text {
                    n.const_text
                } else {
                    own_zero
                };
            }
            if other.name != kept.name {
                kept.name = any_arguments(&kept.name);
            }
        }
        prog.funcs[*first as usize] = kept;
    }
    for g in members.values().flatten() {
        let f = &mut prog.funcs[*g as usize];
        f.flow = FlowFunction {
            body: BodyState::BodyNone as i32,
            ..Default::default()
        };
        f.sites = Vec::new();
    }
    if !members.is_empty() {
        name_the_first(prog, &first_of);
    }
    prog.seal();
    Joined {
        sets: members.len(),
        copies: members.values().map(Vec::len).sum(),
    }
}

/// A field of a generic type is one field for all lists of type arguments:
/// the first of them.
pub fn join_fields(prog: &mut Program) {
    let mut first: HashMap<(String, &str), u32> = HashMap::new();
    let same: Vec<u32> = prog
        .fields
        .iter()
        .zip(0..)
        .map(|(f, i)| match prog.types[f.owner as usize].as_str() {
            owner if owner.ends_with(']') => {
                *first.entry((plain(owner), f.name.as_str())).or_insert(i)
            }
            _ => i,
        })
        .collect();
    let one = |c: Content| match c.kind() {
        ContentKind::Field => Content::field(same[c.payload() as usize]),
        _ => c,
    };
    for f in &mut prog.funcs {
        for st in &mut f.flow.steps {
            for c in [&mut st.content, &mut st.clear].into_iter().flatten() {
                *c = proto_content(one(content_of(c)));
            }
        }
        for c in f
            .endpoints
            .iter_mut()
            .flat_map(|e| {
                e.closed
                    .iter_mut()
                    .chain(&mut e.requests)
                    .chain(&mut e.answer)
            })
            .flat_map(|p| &mut p.path)
        {
            *c = one(*c);
        }
    }
}

/// The functions that have the place in the source text and the size with
/// another function in common, in their order.
fn copies_of_one_place(prog: &Program) -> Vec<u32> {
    let mut at: BTreeMap<(u32, &str, u32, usize, usize), Vec<u32>> = BTreeMap::new();
    for (f, i) in prog.funcs.iter().zip(0..) {
        // an entry of the program is a source of its own
        if f.has_body() && f.line > 0 && f.endpoints.is_empty() {
            at.entry((
                f.repo,
                &f.file,
                f.line,
                f.flow.nodes.len(),
                f.flow.sites.len(),
            ))
            .or_default()
            .push(i);
        }
    }
    let mut copies: Vec<u32> = at.into_values().filter(|v| v.len() > 1).flatten().collect();
    copies.sort_unstable();
    copies
}

/// The functions that each call of `f` can reach, when the type of the
/// receiver is known: the functions for this type.
fn called(f: &Func) -> Vec<Vec<Candidate>> {
    let types = f.concrete_types();
    (0..f.sites.len())
        .map(|s| f.candidates_for(s as u32, &types))
        .collect()
}

/// For each function the first copy that is equal to it.
fn equal_copies(
    prog: &Program,
    named: &BTreeSet<String>,
    copies: &[u32],
    calls: &HashMap<u32, Vec<Vec<Candidate>>>,
) -> Vec<u32> {
    let by_iid: HashMap<&str, u32> = prog
        .funcs
        .iter()
        .zip(0..)
        .map(|(f, i)| (f.iid.as_str(), i))
        .collect();
    let mut externs: HashMap<String, u32> = HashMap::new();
    let count = prog.funcs.len() as u32;
    let extern_of: Vec<u32> = prog
        .externs
        .iter()
        .zip(count..)
        .map(|(e, i)| *externs.entry(plain(e)).or_insert(i))
        .collect();
    let values: HashMap<u32, Vec<u32>> = copies
        .iter()
        .map(|&f| {
            let nodes = prog.funcs[f as usize].flow.nodes.iter();
            let values = nodes.filter(|n| n.kind() == NodeKind::NodeFuncRef);
            // a function that the program does not have is not equal to another one
            (
                f,
                values
                    .map(|n| by_iid.get(n.func.as_str()).copied().unwrap_or(u32::MAX - f))
                    .collect(),
            )
        })
        .collect();

    let mut first_of: Vec<u32> = (0..count).collect();
    let mut code: HashMap<Vec<u8>, u32> = HashMap::new();
    for &f in copies {
        first_of[f as usize] = *code.entry(code_of(prog, named, f, &calls[&f])).or_insert(f);
    }
    drop(code);
    loop {
        let set = |g: u32| first_of.get(g as usize).copied().unwrap_or(g);
        let mut split: HashMap<(u32, Vec<Vec<u32>>), u32> = HashMap::new();
        let mut next = first_of.clone();
        for &f in copies {
            let mut below: Vec<Vec<u32>> = Vec::with_capacity(calls[&f].len() + 1);
            for site in &calls[&f] {
                let mut to: Vec<u32> = site
                    .iter()
                    .map(|c| match c.callee {
                        Callee::Func(g) => set(g),
                        Callee::Extern(e) => extern_of[e as usize],
                    })
                    .collect();
                to.sort_unstable();
                below.push(to);
            }
            below.push(values[&f].iter().map(|&g| set(g)).collect());
            next[f as usize] = *split.entry((set(f), below)).or_insert(f);
        }
        if next == first_of {
            return first_of;
        }
        first_of = next;
    }
}

/// The code of a copy, without the names that can differ between copies: the
/// functions that it calls and the types. A type stays when a value of it
/// gets a mark: the catalog names it, or it can hold no text.
fn code_of(prog: &Program, named: &BTreeSet<String>, f: u32, calls: &[Vec<Candidate>]) -> Vec<u8> {
    let f = &prog.funcs[f as usize];
    let mut flow = f.flow.clone();
    flow.iid.clear();
    flow.symbol = 0;
    for n in &mut flow.nodes {
        n.func.clear();
        let name = &prog.types[n.r#type as usize];
        if prog.consts[n.const_text as usize]
            .strip_suffix("{}")
            .is_some_and(|t| t == name)
        {
            n.const_text = u32::MAX;
        }
        if !prog.text_free_types.contains(&n.r#type) && !named.contains(name) {
            n.r#type = 0;
        }
    }
    let mut out = Vec::new();
    for st in &mut flow.steps {
        for t in std::mem::take(&mut st.decl_types) {
            out.extend(plain(&prog.types[t as usize]).bytes());
        }
        out.push(0);
    }
    for (s, info) in flow.sites.iter_mut().zip(&f.sites) {
        (s.cgf_site, s.callee) = (0, 0);
        s.targets.clear();
        out.extend(
            info.interface_method
                .as_deref()
                .map(plain)
                .unwrap_or_default()
                .bytes(),
        );
        out.push(0);
        out.extend(info.like.as_deref().unwrap_or_default().bytes());
        out.extend([
            0,
            info.closed as u8,
            info.row_only as u8,
            info.unreachable as u8,
            info.remote as u8,
        ]);
    }
    for to in calls {
        out.extend((to.len() as u32).to_le_bytes());
    }
    out.extend(f.ndecl.to_le_bytes());
    out.extend(f.ncap.to_le_bytes());
    out.push(f.ordered as u8);
    out.extend(flow.encode_to_vec());
    out
}

/// The calls and the function values name the first copy.
fn name_the_first(prog: &mut Program, first_of: &[u32]) {
    let iids: Vec<String> = prog.funcs.iter().map(|f| f.iid.clone()).collect();
    let moved: HashMap<&str, &str> = first_of
        .iter()
        .zip(&iids)
        .filter(|(first, iid)| iids[**first as usize] != **iid)
        .map(|(first, iid)| (iid.as_str(), iids[*first as usize].as_str()))
        .collect();
    for f in &mut prog.funcs {
        for n in f
            .flow
            .nodes
            .iter_mut()
            .filter(|n| n.kind() == NodeKind::NodeFuncRef)
        {
            if let Some(first) = moved.get(n.func.as_str()) {
                n.func = first.to_string();
            }
        }
        for site in &mut f.sites {
            let mut seen: Vec<(Callee, u32)> = Vec::new();
            site.candidates.retain_mut(|c| {
                if let Callee::Func(g) = c.callee {
                    c.callee = Callee::Func(first_of[g as usize]);
                }
                let new = !seen.contains(&(c.callee, c.recv_type));
                seen.push((c.callee, c.recv_type));
                new
            });
        }
    }
}

/// A name without its lists of type arguments.
fn plain(name: &str) -> String {
    crate::catalog::plain_name(name)
}

/// The name of a copy that stands for copies with other type arguments.
fn any_arguments(name: &str) -> String {
    let (mut out, mut depth) = (String::new(), 0);
    for c in name.chars() {
        match c {
            '[' => {
                depth += 1;
                if depth == 1 {
                    out.push_str("[...]");
                }
            }
            ']' => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}
