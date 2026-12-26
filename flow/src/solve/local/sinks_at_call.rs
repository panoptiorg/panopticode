//! A sink counts at its call.
//!
//! A library of the same organisation can be a part of the program: its logger
//! has a sink rule, and its body calls the logger of another library, which has
//! a sink rule too. The finding belongs to the line that calls the first one.
//! So a call whose callee has a sink rule of a class does not take over what
//! the body of this callee sends to a sink of the same class. Sinks of other
//! classes inside of the body stay, and a callee without a sink rule changes
//! nothing.

use super::*;

/// For each sink class, the classes that its rules report to, with the kinds
/// that they take: the class itself, and each class that shares its rules
/// (`sinks_of`).
#[derive(Default)]
pub(in crate::solve) struct ReportedClasses(Vec<Vec<(u32, KindSet)>>);

impl ReportedClasses {
    pub(in crate::solve) fn new(cat: &Catalog) -> ReportedClasses {
        let index: HashMap<&str, u32> = cat
            .classes
            .iter()
            .zip(0..)
            .map(|(name, i)| (name.as_str(), i))
            .collect();
        let mut classes = vec![BTreeMap::<u32, KindSet>::new(); cat.classes.len()];
        for s in &cat.sinks {
            let of = &mut classes[index[s.class.as_str()] as usize];
            for (class, kinds) in &s.family {
                *of.entry(index[class.as_str()]).or_default() |= kinds;
            }
        }
        ReportedClasses(
            classes
                .into_iter()
                .map(|c| c.into_iter().collect())
                .collect(),
        )
    }

    /// The kinds of a value for which each report of the class is made at the
    /// call already.
    fn reported(&self, class: u32, at_call: &HashMap<u32, KindSet>) -> KindSet {
        let missing = self.0[class as usize]
            .iter()
            .map(|(c, kinds)| kinds & !at_call.get(c).copied().unwrap_or(0));
        !missing.fold(0, |all, kinds| all | kinds)
    }
}

fn is_text(class: TypeClass) -> bool {
    matches!(class, TypeClass::TypeString | TypeClass::TypeBytes)
}

/// Can each node hold a text? No, when its type is known and is another one. An
/// interface holds what the copies into it bring, when nothing else gives it a
/// value.
fn texts_of(flow: &crate::proto::FlowFunction) -> Vec<bool> {
    let is_interface = |n: u32| flow.nodes[n as usize].type_class() == TypeClass::TypeInterface;
    let mut only_copies: Vec<bool> = flow
        .nodes
        .iter()
        .map(|n| matches!(n.kind(), NodeKind::NodeLocal | NodeKind::NodeArg))
        .collect();
    let mut has_copy = vec![false; flow.nodes.len()];
    for step in &flow.steps {
        match step.op() {
            Op::Copy => has_copy[step.to as usize] = true,
            _ => only_copies[step.to as usize] = false,
        }
    }
    for result in flow.sites.iter().flat_map(|s| &s.results) {
        only_copies[*result as usize] = false;
    }
    let known = flow.nodes.iter().zip(only_copies).zip(has_copy);
    let mut texts: Vec<bool> = known
        .map(|((node, only_copies), has_copy)| match node.type_class() {
            TypeClass::TypeInterface => !(only_copies && has_copy),
            TypeClass::TypeOpaque => true,
            class => is_text(class),
        })
        .collect();
    let copies = || flow.steps.iter().filter(|s| s.op() == Op::Copy);
    loop {
        let mut changed = false;
        for step in copies().filter(|s| is_interface(s.to)) {
            if texts[step.from as usize] && !texts[step.to as usize] {
                texts[step.to as usize] = true;
                changed = true;
            }
        }
        if !changed {
            return texts;
        }
    }
}

impl<W: Weight> Local<'_, W> {
    /// The sink rules that apply to a call with these arguments.
    pub(super) fn sinks_at(&self, gsite: u32, names: &[String], args: &[u32]) -> Vec<u32> {
        let (f, site) = self.prog.site_of_gid(gsite);
        let iid = &self.prog.funcs[f as usize].iid;
        let mut sinks = self.cat.sinks_named(names);
        sinks.retain(|&i| {
            let s = &self.cat.sinks[i as usize];
            (s.arg as usize) < args.len()
                && (!s.text_only || self.can_be_text(args[s.arg as usize]))
                && !crate::refuted::sink(&s.callee, iid, site, s.arg)
        });
        sinks
    }

    /// Is the node a text by its own type?
    pub(super) fn is_text(&self, node: u32) -> bool {
        is_text(self.class_of(node))
    }

    fn can_be_text(&self, node: u32) -> bool {
        let known = self.can_be_text.get_or_init(|| texts_of(&self.func.flow));
        known.get(node as usize).copied().unwrap_or(true)
    }

    /// Does the row of a callee end where only a text counts, and is the
    /// argument something else, for example a struct or a map?
    pub(super) fn is_no_text_for(&self, row: &Row<W>, argument: Port) -> bool {
        let Port::Node(node) = argument else {
            return false;
        };
        row.labels.itself_only && row.in_path.len() == 0 && !self.can_be_text(node)
    }

    /// Takes the rows out that end in a sink that `sinks`, the rules of the
    /// call, report already.
    pub(super) fn drop_rows_of_reported_sinks(&self, sinks: &[u32], rows: &mut Vec<Row<W>>) {
        if sinks.is_empty() {
            return;
        }
        let mut at_call: HashMap<u32, KindSet> = HashMap::default();
        for &i in sinks {
            for (class, kinds) in &self.cat.sinks[i as usize].family {
                *at_call.entry(self.cat.class_index(class)).or_default() |= kinds;
            }
        }
        rows.retain_mut(|r| {
            let Port::SinkClass(class) = r.out_port else {
                return true;
            };
            let reported = self.reported_classes.reported(class, &at_call);
            r.groups.iter_mut().for_each(|g| g.mask &= !reported);
            r.groups.retain(|g| g.mask != 0);
            !r.groups.is_empty()
        });
    }
}
