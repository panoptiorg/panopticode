//! The key that a call argument stands for. A rule can name the map value, or
//! the function, that an object holds under the text of an argument: `{Arg(1)}`.

use crate::algebra::{Content, Path};
use crate::catalog::{Catalog, Keyed};
use crate::ir::Program;
use crate::proto::{FlowFunction, NodeKind, Op};
use std::collections::BTreeSet;

/// For each node: where its copies come from, and if it also gets a value in
/// another way.
pub type Origins = Vec<(Vec<u32>, bool)>;

pub fn origins(flow: &FlowFunction) -> Origins {
    let mut all: Origins = vec![(Vec::new(), false); flow.nodes.len()];
    for st in &flow.steps {
        let to = &mut all[st.to as usize];
        match st.op() {
            Op::Copy => to.0.push(st.from),
            _ => to.1 = true,
        }
    }
    all
}

/// The constant or the global of a node, or the one key that all its copies
/// come from. `None` when the value can be any key.
pub fn key_of(prog: &Program, flow: &FlowFunction, origins: &Origins, node: u32) -> Option<u32> {
    walk(prog, flow, origins, node, &mut BTreeSet::new())
}

fn walk(
    prog: &Program,
    flow: &FlowFunction,
    origins: &Origins,
    node: u32,
    seen: &mut BTreeSet<u32>,
) -> Option<u32> {
    let n = &flow.nodes[node as usize];
    match n.kind() {
        NodeKind::NodeConst => return Some(n.const_text),
        NodeKind::NodeGlobal => return prog.global_key(&n.symbol),
        _ => {}
    }
    if !seen.insert(node) {
        // a cycle of copies adds no origin of its own
        return None;
    }
    let (from, other) = &origins[node as usize];
    if *other || from.is_empty() {
        return None;
    }
    let mut key: Option<u32> = None;
    for f in from {
        if seen.contains(f) {
            continue;
        }
        let k = walk(prog, flow, origins, *f, seen)?;
        if *key.get_or_insert(k) != k {
            return None;
        }
    }
    key
}

/// The path of a rule at one call: each item that an argument names is the map
/// value under the key of this argument, or under any key when it is not known.
pub fn at_call(
    cat: &Catalog,
    path: Path,
    keyed: &[Keyed],
    mut key: impl FnMut(u32) -> Option<u32>,
) -> Path {
    if keyed.is_empty() {
        return path;
    }
    let mut items: Vec<Content> = path.items().to_vec();
    for k in keyed {
        if let Some(key) = key(k.arg) {
            items[k.item] = Content::map_value_at(cat.key_texts.of(k.text, key));
        }
    }
    Path::from_items(&items, path.rest()).0
}
