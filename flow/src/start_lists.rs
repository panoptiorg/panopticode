//! The functions that a start holds.
//!
//! The outside calls a start, so no call of the program says which function a
//! captured variable of it holds:
//!
//! ```go
//! func handle(save func(string)) http.HandlerFunc {
//!     return func(w http.ResponseWriter, r *http.Request) { save(r.FormValue("x")) }
//! }
//! ```
//!
//! Each closure that the code makes can get a request. So each function that
//! the code gives to `handle` can run, and the captured variable stands for the
//! list of all of them. [`add`] makes a variable of the program for this list:
//! where the code makes the closure, the captured value goes into the list too.
//! `solve::places` then gives the functions of the list to the call in the
//! start.
//!
//! The receiver of a function type is the same thing:
//!
//! ```go
//! type action func(string)
//!
//! func (a action) ServeHTTP(w http.ResponseWriter, r *http.Request) { a(r.FormValue("x")) }
//! ```
//!
//! A value of the type goes into the list where it becomes an interface value.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::algebra::{Base, Content};
use crate::captures::function_at;
use crate::ir::{proto_content, Func, Program};
use crate::proto::content::C;
use crate::proto::{Node, NodeKind, Op, Step, TypeClass};

/// The variables with the lists.
#[derive(Clone, Debug, Default)]
pub struct StartLists {
    /// For a start and the port that holds the function: the variable.
    of: BTreeMap<(u32, Base), u32>,
    variables: BTreeSet<u32>,
    /// The starts that take nothing but the request.
    plain: BTreeSet<u32>,
}

impl StartLists {
    /// The variable with the functions that the start `f` holds at `at`.
    pub fn variable(&self, f: u32, at: Base) -> Option<u32> {
        self.of.get(&(f, at)).copied()
    }

    /// The function is a start itself, and the start that holds it gives it
    /// nothing more: a middleware calls the next handler with the same request.
    pub fn gets_no_more(&self, f: u32) -> bool {
        self.plain.contains(&f)
    }

    /// Is the variable one of these lists?
    pub fn has(&self, variable: u32) -> bool {
        self.variables.contains(&variable)
    }

    pub fn len(&self) -> usize {
        self.of.len()
    }

    pub fn is_empty(&self) -> bool {
        self.of.is_empty()
    }
}

/// See the module.
pub fn add(prog: &mut Program) {
    let functions = Functions::new(prog);
    let mut names: HashMap<String, usize> = HashMap::new();
    let mut wanted: Vec<(u32, Base, String)> = Vec::new();
    // the starts that are a method of a function type, by this type
    let mut methods: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for (f, g) in prog.funcs.iter().zip(0..) {
        if f.endpoints.is_empty() || !f.has_body() {
            continue;
        }
        let captured = f.ndecl..f.ndecl + f.ncap;
        let mut ports = BTreeSet::new();
        for n in &f.flow.nodes {
            match n.kind() {
                NodeKind::NodeParam if captured.contains(&n.index) && functions.holds(prog, n) => {
                    ports.insert(Base::Param(n.index));
                }
                NodeKind::NodeReceiver
                    if n.type_class() == TypeClass::TypeFunction && n.r#type != 0 =>
                {
                    ports.insert(Base::Receiver);
                    methods.entry(n.r#type).or_default().push(g);
                }
                _ => {}
            }
        }
        for at in ports {
            let name = match at {
                Base::Param(i) => format!("{}#cap{}", f.name, i - f.ndecl),
                Base::Receiver => format!("{}#receiver", f.name),
            };
            let same = names.entry(name.clone()).or_default();
            *same += 1;
            wanted.push((
                g,
                at,
                if *same > 1 {
                    format!("{name}~{same}")
                } else {
                    name
                },
            ));
        }
    }
    if wanted.is_empty() {
        return;
    }
    let mut lists = StartLists {
        plain: (0..prog.funcs.len() as u32)
            .filter(|&f| takes_only_the_request(prog, &prog.funcs[f as usize]))
            .collect(),
        ..StartLists::default()
    };
    for (g, at, name) in wanted {
        let s = prog.symbol(&name);
        lists.of.insert((g, at), s);
        lists.variables.insert(s);
    }
    let index: HashMap<&str, u32> = prog
        .funcs
        .iter()
        .zip(0..)
        .map(|(f, g)| (f.iid.as_str(), g))
        .collect();
    let puts: Vec<Vec<Put>> = prog
        .funcs
        .iter()
        .map(|f| puts_of(prog, f, &lists, &methods, &index))
        .collect();
    let of_variable = |&v: &u32| (v, prog.symbols[v as usize].clone());
    let names: HashMap<u32, String> = lists.variables.iter().map(of_variable).collect();
    for (f, puts) in prog.funcs.iter_mut().zip(puts) {
        // from the last one on: the numbers of the steps before stay the same
        for p in puts.into_iter().rev() {
            let list = list_node(f, &names[&p.variable]);
            insert(f, p, list);
        }
    }
    prog.start_lists = lists;
    prog.seal();
}

/// Is the function a start whose other parameters bring no data: a context, or
/// a writer for the answer?
fn takes_only_the_request(prog: &Program, f: &Func) -> bool {
    let of_request = |i: u32| f.endpoints.iter().any(|e| e.params.contains(&i));
    let writes = |t: u32| {
        prog.iface_methods
            .get(&t)
            .is_some_and(|m| m.contains("Write"))
    };
    !f.endpoints.is_empty()
        && f.flow
            .nodes
            .iter()
            .filter(|n| n.kind() == NodeKind::NodeParam && n.index < f.ndecl)
            .all(|n| {
                of_request(n.index)
                    || n.type_class() == TypeClass::TypeContext
                    || (n.type_class() == TypeClass::TypeInterface && writes(n.r#type))
            })
}

/// After the step `after` the value of the node `from` goes into the list.
struct Put {
    after: usize,
    from: u32,
    variable: u32,
}

fn puts_of(
    prog: &Program,
    f: &Func,
    lists: &StartLists,
    methods: &BTreeMap<u32, Vec<u32>>,
    index: &HashMap<&str, u32>,
) -> Vec<Put> {
    let mut out = Vec::new();
    for (after, st) in f.flow.steps.iter().enumerate() {
        let mut put = |g: u32, at: Base| {
            if let Some(variable) = lists.variable(g, at) {
                out.push(Put {
                    after,
                    from: st.from,
                    variable,
                });
            }
        };
        match (st.op(), st.content.as_ref().and_then(|c| c.c.as_ref())) {
            (Op::Store, Some(C::Capture(k))) => {
                if let Ok(Some(&g)) = function_at(f, st.to).map(|n| n.and_then(|n| index.get(n))) {
                    put(g, Base::Param(prog.funcs[g as usize].ndecl + k));
                }
            }
            (Op::Copy, None) if !methods.is_empty() => {
                let [from, to] = [st.from, st.to].map(|n| &f.flow.nodes[n as usize]);
                if to.type_class() == TypeClass::TypeInterface {
                    for &g in methods.get(&from.r#type).into_iter().flatten() {
                        put(g, Base::Receiver);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// The node of the variable in the function.
fn list_node(f: &mut Func, name: &str) -> u32 {
    let nodes = &mut f.flow.nodes;
    let known = nodes
        .iter()
        .position(|n| n.kind() == NodeKind::NodeGlobal && n.symbol == name);
    known.unwrap_or_else(|| {
        nodes.push(Node {
            kind: NodeKind::NodeGlobal as i32,
            symbol: name.to_string(),
            type_class: TypeClass::TypeCollection as i32,
            ..Default::default()
        });
        nodes.len() - 1
    }) as u32
}

/// Add the step that puts the value into the list. The blocks count their
/// steps, and a call counts the steps that run before it in its block.
fn insert(f: &mut Func, p: Put, list: u32) {
    let step = Step {
        from: p.from,
        to: list,
        op: Op::Store as i32,
        content: Some(proto_content(Content::element())),
        ..Default::default()
    };
    f.flow.steps.insert(p.after + 1, step);
    let (mut steps, mut sites) = (0, 0);
    for b in &mut f.flow.blocks {
        let (first, first_site) = (steps, sites);
        steps += b.steps as usize;
        sites += b.sites as usize;
        if p.after < steps {
            let before = (p.after - first) as u32;
            b.steps += 1;
            for s in &mut f.flow.sites[first_site..sites] {
                s.step += (s.step > before) as u32;
            }
            return;
        }
    }
}

/// The types of functions.
struct Functions<'a> {
    named: HashSet<&'a str>,
}

impl Functions<'_> {
    fn new(prog: &Program) -> Functions<'_> {
        let nodes = prog.funcs.iter().flat_map(|f| &f.flow.nodes);
        let named = nodes
            .filter(|n| n.type_class() == TypeClass::TypeFunction)
            .map(|n| prog.types[n.r#type as usize].as_str())
            .filter(|t| !t.is_empty());
        Functions {
            named: named.collect(),
        }
    }

    /// Is the value a function, or a pointer to one, or a list or a map of
    /// functions?
    fn holds(&self, prog: &Program, n: &Node) -> bool {
        let mut t = Some(prog.types[n.r#type as usize].as_str());
        n.type_class() == TypeClass::TypeFunction
            || std::iter::from_fn(|| {
                t = inner(t?);
                t
            })
            .any(|t| t.starts_with("func(") || self.named.contains(t))
    }
}

/// The type of the values of a pointer, a list or a map: `int` of `*int`,
/// `[]int` and `map[string]int`.
fn inner(t: &str) -> Option<&str> {
    if let Some(t) = t.strip_prefix('*') {
        return Some(t);
    }
    let rest = t.strip_prefix("map[").or_else(|| t.strip_prefix('['))?;
    let mut open = 1;
    let end = rest.find(|c| {
        open += (c == '[') as i32 - (c == ']') as i32;
        open == 0
    })?;
    Some(&rest[end + 1..])
}
