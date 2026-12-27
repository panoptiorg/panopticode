//! The trace: an output-only helper that prints, for one named function, the
//! rows of its summary by port, and for one named sink site the chain
//! backward from the sink: who delivered what into which port at each level,
//! and the first level where no fact arrives at the port the chain needs.
//! It records during the solve and prints after it; it changes no result.
//! Every part is bounded (facts per port, chain depth, lines), so it is safe
//! to run on a large program.

use std::collections::BTreeMap;

use crate::algebra::many_names;
use crate::algebra::Guess;
use crate::algebra::KindSet;
use crate::algebra::Port;
use crate::algebra::Row;
use crate::algebra::Weight;
use crate::ir::Program;
use crate::proto::NodeKind;
use crate::solve::Summary;

/// One delivered fact, in the terms of the trace: who delivered it (the
/// function whose solve composed it), at which call site of that function,
/// which port and path it entered the function by, which path it left by,
/// and the kinds it carries (the OR of the group masks).
#[derive(Clone, Debug)]
pub struct FactT {
    pub caller: u32,
    pub site: u32,
    pub in_port: String,
    pub in_path: String,
    pub out_path: String,
    pub kinds: KindSet,
    pub keeps: bool,
}

/// The facts one (callee, port) pair received: the count and the first
/// `FACTS_CAP` of them.
#[derive(Clone, Debug, Default)]
pub struct Delivered {
    pub count: u64,
    pub facts: Vec<FactT>,
}

const FACTS_CAP: usize = 8;
const SINK_HITS_CAP: usize = 16;
const DELIVERIES_CAP: usize = 40_000;
/// The longest guess text the trace prints in full.
const GUESS_TEXT_CAP: usize = 120;

/// The census name of one guess atom, in trace text form. The solve keeps
/// the same names in its bound census (`solve::local` `guess_atom`).
fn guess_text(prog: &Program, g: &Guess) -> String {
    let cname = |c: u32| prog.callee_name(prog.callee_from_id(c)).to_string();
    match g {
        Guess::Leaf { callee, i, j } => format!("assumed:{}:{i}->{j}", cname(*callee)),
        Guess::LeafOut {
            callee,
            arg,
            target,
        } => format!("leaf_out:{}:{arg}->{}", cname(*callee), target),
        Guess::Disp { site, target } => format!("dispatch:{site}:{}", cname(*target)),
        Guess::Type { ty, .. } => format!("dispatch:{}", prog.types[*ty as usize]),
        Guess::Types => "dispatch:many types".to_string(),
        Guess::Widened => "widened".to_string(),
        Guess::Untyped(c) => format!("untyped:{}", cname(*c)),
        Guess::Calls { callee, arg } => format!("calls:{}:{arg}", cname(*callee)),
        Guess::SolveBound(c) => format!("solve-bound:{c}"),
        Guess::Many(bits) => format!("many:{}", many_names(*bits).join(",")),
        Guess::RemoteResult { callee, i, j } => {
            format!("remote:{}:{i}->{j}", cname(*callee))
        }
        Guess::CallbackResult { callee } => format!("callback:{}", cname(*callee)),
        Guess::Object { func, step } => {
            format!("object:{}:{step}", prog.funcs[*func as usize].name)
        }
        Guess::ObjectOfCall { site } => format!("object-of-call:{site}"),
        Guess::OneOf { func } => format!("one-of:{}", prog.funcs[*func as usize].name),
        Guess::SameCallback { func } => {
            format!("same-callback:{}", prog.funcs[*func as usize].name)
        }
    }
}

/// A text cut to at most `GUESS_TEXT_CAP` chars, with `…` when it cut.
fn cut_text(s: &str) -> String {
    if s.chars().count() > GUESS_TEXT_CAP {
        let cut: String = s.chars().take(GUESS_TEXT_CAP).collect();
        format!("{cut}…")
    } else {
        s.to_string()
    }
}

/// The extra text of one row, after " | ": per group the kind mask, the
/// size of the cheapest guess set, up to 3 guess texts, and whether the
/// row carries the widened mark (the solve marks a widened row by the
/// `Guess::Widened` atom in the group weights, see `solve::local`
/// `widened`).
fn row_extra<W: Weight>(prog: &Program, r: &Row<W>) -> String {
    let mut parts: Vec<String> = Vec::new();
    for g in &r.groups {
        let guesses = g.w.cheapest();
        let widened = guesses.iter().any(|x| matches!(x, Guess::Widened));
        let texts: Vec<String> = guesses
            .iter()
            .take(3)
            .map(|x| cut_text(&guess_text(prog, x)))
            .collect();
        parts.push(format!(
            "mask {:#x} n={} [{}] widened={}",
            g.mask,
            guesses.len(),
            texts.join(", "),
            if widened { "yes" } else { "no" }
        ));
    }
    format!(" | {}", parts.join("; "))
}

/// The recording of one solve. Set `sink_gsite` to trace one sink site,
/// `funcs` to name the functions whose deliveries into callees are recorded.
pub struct Trace {
    /// The global site id of the traced sink call.
    pub sink_gsite: Option<u32>,
    /// The callee names of the sink rules that match the traced site: the
    /// deliveries into these are always recorded.
    pub sink_callees: Vec<String>,
    /// The functions whose summaries are printed and whose deliveries into
    /// callees are recorded.
    pub funcs: Vec<u32>,
    /// Deliveries into callees: (callee name, port) -> facts.
    pub deliveries: BTreeMap<(String, String), Delivered>,
    /// The facts that composed to the traced sink.
    pub sink_hits: Vec<FactT>,
    pub truncated: bool,
    /// The facts kept per delivery and per level of the sink report (the
    /// `--trace-facts` option).
    pub facts_cap: usize,
}

impl Default for Trace {
    fn default() -> Trace {
        Trace {
            sink_gsite: None,
            sink_callees: Vec::new(),
            funcs: Vec::new(),
            deliveries: BTreeMap::new(),
            sink_hits: Vec::new(),
            truncated: false,
            facts_cap: FACTS_CAP,
        }
    }
}

impl Trace {
    pub fn record_delivery(&mut self, callee: &str, port: &str, f: FactT) {
        if self.deliveries.len() >= DELIVERIES_CAP {
            self.truncated = true;
            return;
        }
        let d = self
            .deliveries
            .entry((callee.to_string(), port.to_string()))
            .or_default();
        d.count += 1;
        if d.facts.len() < self.facts_cap {
            d.facts.push(f);
        }
    }

    pub fn record_sink_hit(&mut self, f: FactT) {
        if self.sink_hits.len() < SINK_HITS_CAP {
            self.sink_hits.push(f);
        }
    }

    /// The deliveries into `callee` at `port`.
    pub fn at(&self, callee: &str, port: &str) -> Option<&Delivered> {
        self.deliveries.get(&(callee.to_string(), port.to_string()))
    }

    /// The ports of `callee` that received facts, with counts.
    pub fn ports_of(&self, callee: &str) -> Vec<(&str, u64)> {
        self.deliveries
            .iter()
            .filter(|((c, _), _)| c == callee)
            .map(|((_, p), d)| (p.as_str(), d.count))
            .collect()
    }

    /// The functions that delivered anything into `callee`.
    pub fn callers_of(&self, callee: &str) -> Vec<u32> {
        let mut out: Vec<u32> = self
            .deliveries
            .iter()
            .filter(|((c, _), _)| c == callee)
            .flat_map(|(_, d)| d.facts.iter().map(|f| f.caller).collect::<Vec<_>>())
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// The field names of one trace block: the first time a field id appears
/// in a printed line, the line names it as `fN(Owner.name)`, so a reader
/// does not need the Flow IR dump to know which field `f694` is. Later
/// occurrences of the same field stay plain `fN`.
#[derive(Default)]
pub struct FieldNamer {
    seen: std::collections::BTreeSet<u32>,
}

impl FieldNamer {
    /// Rewrite the first occurrence of each field id in `text` to
    /// `fN(Owner.name)`. A token is an `f` followed by digits at a token
    /// boundary (not inside a word or a hex number).
    pub fn annotate(&mut self, prog: &Program, text: &str) -> String {
        let chars: Vec<char> = text.chars().collect();
        let mut out = String::with_capacity(text.len() + 32);
        let mut i = 0usize;
        while i < chars.len() {
            let c = chars[i];
            let boundary = i == 0 || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '_');
            if c == 'f' && boundary && i + 1 < chars.len() && chars[i + 1].is_ascii_digit() {
                let mut j = i + 1;
                while j < chars.len() && chars[j].is_ascii_digit() {
                    j += 1;
                }
                let id: u32 = chars[i + 1..j]
                    .iter()
                    .collect::<String>()
                    .parse()
                    .unwrap_or(u32::MAX);
                for ch in &chars[i..j] {
                    out.push(*ch);
                }
                if id != u32::MAX && self.seen.insert(id) {
                    if let Some(fi) = prog.fields.get(id as usize) {
                        let owner = prog
                            .types
                            .get(fi.owner as usize)
                            .map(|s| s.as_str())
                            .unwrap_or("");
                        if owner.is_empty() {
                            out.push_str(&format!("({})", fi.name));
                        } else {
                            out.push_str(&format!("({owner}.{})", fi.name));
                        }
                    }
                }
                i = j;
                continue;
            }
            out.push(c);
            i += 1;
        }
        out
    }
}

/// The rows of one summary, grouped by input port, in the trace form. Open
/// call ports (a `Fn` port) are marked. Bounded: the first `rows_cap` rows
/// per port, `ports_cap` ports. A `SinkClass` row names its class and
/// lists its members: the sink sites (file:line, argument, callee) and the
/// call members of the class, so a reader can tell whether a sink site is
/// in the row or was dropped. Field ids are named on first sight.
pub fn summary_rows<W: Weight>(
    prog: &Program,
    cat: &crate::catalog::Catalog,
    s: &Summary<W>,
    rows_cap: usize,
    ports_cap: usize,
    extras: bool,
    port_prefixes: &[String],
    namer: &mut FieldNamer,
) -> Vec<String> {
    let mut by_port: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut open = 0usize;
    for r in &s.rows {
        // A port filter: only the ports whose Debug text starts with one of
        // the prefixes print (`--trace-port`).
        let key = format!("{:?}", r.in_port);
        if !port_prefixes.is_empty() && !port_prefixes.iter().any(|p| key.starts_with(p)) {
            continue;
        }
        let has_fn = matches!(r.in_port, Port::Fn(..)) || matches!(r.out_port, Port::Fn(..));
        // The field names go on at print time (below), not here: the rows
        // print grouped by port, so an annotation made in row order would
        // sit in a group the reader has not reached yet.
        let mut line = format!(
            "    {:?} [{:?}] -> {:?} [{:?}]{}",
            r.in_port,
            r.in_path,
            r.out_port,
            r.out_path,
            if has_fn { "  OPEN-CALL" } else { "" }
        );
        if extras {
            line.push_str(&row_extra(prog, r));
        }
        // A sink-class row names its class and lists its members: the sink
        // sites (file:line, argument, callee) and the call members of the
        // class, so a reader can tell whether a sink site is in the row or
        // was dropped.
        let mut extra: Vec<String> = Vec::new();
        if let Port::SinkClass(ci) = r.out_port {
            let class = cat
                .classes
                .get(ci as usize)
                .map(|s| s.as_str())
                .unwrap_or("?");
            extra.push(format!("      class {class}; members:"));
            let mut n = 0usize;
            for (key, fr) in &s.frames {
                if key.2 != ci {
                    continue;
                }
                for m in fr.members() {
                    if n >= 12 {
                        extra.push("      ... more members".to_string());
                        break;
                    }
                    n += 1;
                    match m {
                        crate::solve::SinkMember::Local { site, arg, .. } => {
                            let (fid, si) = prog.site_of_gid(*site);
                            let f = &prog.funcs[fid as usize];
                            let line = f.flow.sites.get(si as usize).map_or(0, |s| s.line);
                            extra.push(format!(
                                "        sink {} ({}:{line}) arg {arg} — {}",
                                f.name,
                                f.file,
                                site_callee_text(prog, fid, si),
                            ));
                        }
                        crate::solve::SinkMember::Call { site, callee, .. } => {
                            let (fid, si) = prog.site_of_gid(*site);
                            let f = &prog.funcs[fid as usize];
                            let line = f.flow.sites.get(si as usize).map_or(0, |s| s.line);
                            let cn = prog.callee_name(prog.callee_from_id(*callee));
                            extra.push(format!("        call ({}:{line}) callee {cn}", f.file,));
                        }
                    }
                }
            }
            if n == 0 {
                extra.push("        (no members recorded)".to_string());
            }
        }
        if has_fn {
            open += 1;
        }
        let v = by_port.entry(key).or_default();
        if v.len() < rows_cap {
            if extra.is_empty() {
                v.push(line);
            } else {
                v.push(format!("{line}\n{}", extra.join("\n")));
            }
        }
    }
    let mut out = Vec::new();
    let mut shown = 0usize;
    let mut hidden_rows = 0usize;
    for (p, lines) in &by_port {
        if shown >= ports_cap {
            hidden_rows += lines.len();
            continue;
        }
        shown += 1;
        out.push(format!("  in port {p}: {} row(s)", lines.len()));
        for l in lines {
            out.push(namer.annotate(prog, l));
        }
    }
    if hidden_rows > 0 {
        out.push(format!("  ... {hidden_rows} more row(s) in further ports"));
    }
    out.push(format!("  open-call rows: {open}"));
    out
}

/// The callee of a site, in trace text form: the first candidate, or the
/// interface method as written.
fn site_callee_text(prog: &Program, fid: u32, si: u32) -> String {
    let f = &prog.funcs[fid as usize];
    if let Some(m) = &f.sites[si as usize].interface_method {
        return m.clone();
    }
    match f.sites[si as usize].candidates.first() {
        Some(c) => prog.callee_name(c.callee).to_string(),
        None => "a function value".to_string(),
    }
}

/// The ports of `fid` that can feed `start` (a node of its flow): the
/// backward walk over copies, loads, stores and derives, in trace text
/// form. A step into a call result is reported as such and stops: the
/// delivery records of that callee continue the chain. Bounded.
fn feed_ports(prog: &Program, fid: u32, start: u32) -> Vec<String> {
    let f = &prog.funcs[fid as usize];
    let mut out = Vec::new();
    let mut seen: std::collections::BTreeSet<(u32, String)> = std::collections::BTreeSet::new();
    let mut stack = vec![(start, String::new())];
    while let Some((node, path)) = stack.pop() {
        if out.len() >= 24 || !seen.insert((node, path.clone())) {
            continue;
        }
        let n = &f.flow.nodes[node as usize];
        match n.kind() {
            NodeKind::NodeParam => {
                out.push(format!("Param({}) [{}]", n.index, path));
            }
            NodeKind::NodeReceiver => {
                out.push(format!("Receiver [{}]", path));
            }
            NodeKind::NodeGlobal => {
                out.push(format!("Global({}) [{}]", n.symbol, path));
            }
            _ => {
                // a call result? find the site that produces this node
                let mut via = None;
                for (si, s) in f.flow.sites.iter().enumerate() {
                    if s.results.contains(&node) {
                        via = Some((si, s));
                        break;
                    }
                }
                if let Some((si, _s)) = via {
                    let callee = site_callee_text(prog, fid, si as u32);
                    let line = f.flow.sites[si].line;
                    out.push(format!(
                        "the result of {callee} (site {si}, line {line}) [{}]",
                        path
                    ));
                    continue;
                }
                for st in &f.flow.steps {
                    if st.to != node {
                        continue;
                    }
                    match st.op() {
                        crate::proto::Op::Copy | crate::proto::Op::Derive => {
                            stack.push((st.from, path.clone()));
                        }
                        crate::proto::Op::Load => {
                            let c = st
                                .content
                                .as_ref()
                                .map(crate::ir::content_of)
                                .map(|c| format!("{c:?}"))
                                .unwrap_or_else(|| "?".into());
                            stack.push((st.from, format!("{c}.{}", path)));
                        }
                        crate::proto::Op::Store => {
                            // the value was written into `to` under the first
                            // item of the path; the stored value is the rest
                            let item = st
                                .content
                                .as_ref()
                                .map(crate::ir::content_of)
                                .map(|c| format!("{c:?}"))
                                .unwrap_or_default();
                            let rest = path
                                .strip_prefix(&item)
                                .map(|s| s.to_string())
                                .unwrap_or_else(|| path.clone());
                            stack.push((st.from, rest));
                        }
                    }
                }
            }
        }
    }
    out
}

/// The chain backward from the traced sink: the sink row, the in-ports of
/// the sink function that feed the sink argument, and level by level the
/// deliveries at the port the chain needs, until the first level where no
/// fact arrives. Bounded by the recorded facts and the depth cap.
pub fn trace_sink_report(prog: &Program, t: &Trace, file: &str, line: u32) {
    const DEPTH_CAP: usize = 10;
    // one namer for the whole report: a field id is named the first time
    // it appears in it
    let mut namer = FieldNamer::default();
    eprintln!("trace sink {file}:{line}");
    let Some(gsite) = t.sink_gsite else { return };
    let (fid, si) = prog.site_of_gid(gsite);
    let f = &prog.funcs[fid as usize];
    eprintln!(
        "  sink call in {} ({}:{}), site {si}",
        f.name, f.file, f.line
    );
    let callee = site_callee_text(prog, fid, si);
    eprintln!("  callee {callee}");
    for name in &t.sink_callees {
        for (port, count) in t.ports_of(name) {
            eprintln!("  delivered into {name} at {port}: {count} fact(s)");
            if let Some(d) = t.at(name, port) {
                for ft in &d.facts {
                    eprintln!(
                        "    from {} (site {}) by {} [{}], kinds {:#x}, keeps {}",
                        prog.funcs[ft.caller as usize].name,
                        ft.site,
                        namer.annotate(prog, &ft.in_port),
                        namer.annotate(prog, &ft.in_path),
                        ft.kinds,
                        ft.keeps
                    );
                }
            }
        }
    }
    eprintln!("  facts at the sink: {}", t.sink_hits.len());
    for ft in &t.sink_hits {
        eprintln!(
            "    by {} [{}] out [{}], kinds {:#x}, keeps {}",
            namer.annotate(prog, &ft.in_port),
            namer.annotate(prog, &ft.in_path),
            namer.annotate(prog, &ft.out_path),
            ft.kinds,
            ft.keeps
        );
    }
    // the in-ports of the sink function that feed the sink argument
    let mut needs: Vec<(u32, String, String)> = Vec::new();
    let site = &f.flow.sites[si as usize];
    for (i, &a) in site.args.iter().enumerate() {
        for need in feed_ports(prog, fid, a) {
            needs.push((fid, format!("arg {i}: {need}"), String::new()));
        }
    }
    eprintln!("  in-ports that feed the sink arguments of {}:", f.name);
    for (_, need, _) in &needs {
        eprintln!("    {}", namer.annotate(prog, need));
    }
    // walk up over the recorded deliveries
    let mut seen: std::collections::BTreeSet<(u32, String)> = std::collections::BTreeSet::new();
    let mut level: Vec<(u32, String, String)> = needs;
    for depth in 1..=DEPTH_CAP {
        if level.is_empty() {
            return;
        }
        let mut next: Vec<(u32, String, String)> = Vec::new();
        eprintln!("  level {depth}:");
        for (fid, port, path) in &level {
            let name = &prog.funcs[*fid as usize].name;
            let key = (*fid, format!("{port}[{path}]"));
            if !seen.insert(key) {
                continue;
            }
            // the port that the chain needs, as the deliveries key: the need
            // reads "arg i: Param(n) [path]"; the recorded port is the Port
            // form before the bracket
            let port_key = port
                .split(' ')
                .find(|s| s.contains('('))
                .unwrap_or(port)
                .to_string();
            let delivered = t.at(name, &port_key);
            match delivered {
                Some(d) if d.count > 0 => {
                    eprintln!("    {name} needs {port}: {} fact(s) arrived", d.count);
                    for ft in d.facts.iter().take(t.facts_cap) {
                        let cf = &prog.funcs[ft.caller as usize];
                        eprintln!(
                            "      from {} (site {}) by {} [{}], kinds {:#x}",
                            cf.name,
                            ft.site,
                            namer.annotate(prog, &ft.in_port),
                            namer.annotate(prog, &ft.in_path),
                            ft.kinds
                        );
                        match ft.in_port.split('(').next().unwrap_or("") {
                            "Src" | "Endpoint" | "Global" => {
                                eprintln!("        chain origin: {}", ft.in_port);
                            }
                            "Fn" | "FuncRef" => {
                                eprintln!(
                                    "        the value arrives as a function value: {}",
                                    ft.in_port
                                );
                            }
                            _ => {
                                next.push((ft.caller, ft.in_port.clone(), ft.in_path.clone()));
                            }
                        }
                    }
                    if d.count as usize > d.facts.len() {
                        eprintln!(
                            "      ... {} more fact(s) not shown",
                            d.count as usize - d.facts.len()
                        );
                    }
                }
                _ => {
                    eprintln!("    STOP: no fact arrives at {port} of {name}");
                    let ports = t.ports_of(name);
                    if ports.is_empty() {
                        eprintln!("      (no recordings for {name}; name it with --trace-fn)");
                    } else {
                        for (p, c) in ports.iter().take(12) {
                            eprintln!("      what {} received instead: {p} x{c}", name);
                        }
                    }
                }
            }
        }
        level = next;
    }
}
