//! Why is there no route? The question names the line of a sink and the
//! functions that lead to it, the outer one first. The answer says for each
//! function which of its inputs reach the sink. The value stops in the last
//! function without such an input: its call of the next function gives an
//! argument that the solve does not connect with an input.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::algebra::{Port, Weight};
use crate::ir::Program;
use crate::solve::{SinkFrameKey, SinkMember, Summary};
use crate::trace::FieldNamer;

/// The inputs that the text of one function names.
const INPUTS: usize = 12;

/// `file:line`; the file can be a suffix of the path.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    file: String,
    line: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    sink: Place,
    /// Where each function is declared.
    chain: Vec<Place>,
}

/// One question for each line: the sink, then the functions, with tabs
/// between them.
pub fn questions(text: &str) -> Result<Vec<Question>, String> {
    let place = |s: &str| {
        let (file, line) = s
            .trim()
            .rsplit_once(':')
            .ok_or_else(|| format!("no file:line: {s}"))?;
        let line = line.parse().map_err(|_| format!("no line number: {s}"))?;
        Ok(Place {
            file: file.to_string(),
            line,
        })
    };
    let lines = text.lines().filter(|l| !l.trim().is_empty());
    lines
        .map(|l| {
            let mut places = l
                .split('\t')
                .map(place)
                .collect::<Result<Vec<Place>, String>>()?;
            let sink = places.remove(0);
            Ok(Question {
                sink,
                chain: places,
            })
        })
        .collect()
}

impl Place {
    fn is(&self, file: &str, line: u32) -> bool {
        let same = file
            .strip_suffix(self.file.as_str())
            .is_some_and(|x| x.is_empty() || x.ends_with('/'));
        line == self.line && same
    }
}

struct Search<'a, W> {
    prog: &'a Program,
    summaries: &'a [Option<Summary<W>>],
    sink: &'a Place,
    known: HashMap<(u32, SinkFrameKey), bool>,
}

impl<W: Weight> Search<'_, W> {
    fn site_is_sink(&self, site: u32) -> bool {
        let (f, si) = self.prog.site_of_gid(site);
        let f = &self.prog.funcs[f as usize];
        f.flow
            .sites
            .get(si as usize)
            .is_some_and(|s| self.sink.is(&f.file, s.line))
    }

    /// Does the sink frame of the function lead to the sink?
    fn leads(&mut self, f: u32, key: SinkFrameKey) -> bool {
        if let Some(known) = self.known.get(&(f, key)) {
            return *known;
        }
        // a call of itself adds no way
        self.known.insert((f, key), false);
        let mut open = vec![(f, key)];
        let mut seen: BTreeSet<(u32, SinkFrameKey)> = BTreeSet::from([(f, key)]);
        let mut found = false;
        while let Some((g, k)) = open.pop() {
            let frame = self.summaries[g as usize]
                .as_ref()
                .and_then(|s| s.frames.get(&k));
            for m in frame.into_iter().flat_map(|f| f.members()) {
                match m {
                    SinkMember::Local { site, .. } => found |= self.site_is_sink(*site),
                    SinkMember::Call { callee, key, .. } => {
                        if (*callee as usize) < self.summaries.len() && seen.insert((*callee, *key))
                        {
                            match self.known.get(&(*callee, *key)) {
                                Some(true) => found = true,
                                _ => open.push((*callee, *key)),
                            }
                        }
                    }
                }
            }
            if found {
                break;
            }
        }
        self.known.insert((f, key), found);
        found
    }
}

fn input_name(p: Port) -> Option<String> {
    Some(match p {
        Port::Param(i) => format!("parameter {}", i + 1),
        Port::Receiver => "receiver".to_string(),
        Port::Fn(..) => "result of a function value".to_string(),
        Port::Global(_) => "package variable".to_string(),
        Port::Endpoint(..) | Port::Src(..) => "source".to_string(),
        _ => return None,
    })
}

/// The text of the answers, one block for each question.
pub fn answers<W: Weight>(
    prog: &Program,
    summaries: &[Option<Summary<W>>],
    questions: &[Question],
) -> Vec<String> {
    let mut at: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for (i, f) in prog.funcs.iter().enumerate() {
        at.entry(f.line).or_default().push(i as u32);
    }
    let mut out = Vec::new();
    for q in questions {
        out.push(format!("why-not {}:{}", q.sink.file, q.sink.line));
        let mut search = Search {
            prog,
            summaries,
            sink: &q.sink,
            known: HashMap::new(),
        };
        for place in &q.chain {
            let funcs = at.get(&place.line).into_iter().flatten().copied();
            let funcs: Vec<u32> = funcs
                .filter(|f| place.is(&prog.funcs[*f as usize].file, place.line))
                .collect();
            let mut inputs: BTreeMap<String, bool> = BTreeMap::new();
            let mut names: BTreeSet<&str> = BTreeSet::new();
            for &f in &funcs {
                names.insert(&prog.funcs[f as usize].name);
                let Some(s) = &summaries[f as usize] else {
                    continue;
                };
                for (key, frame) in &s.frames {
                    let Some(name) = input_name(key.0) else {
                        continue;
                    };
                    if search.leads(f, *key) {
                        let sure = frame
                            .runs
                            .iter()
                            .flat_map(|r| r.groups.iter())
                            .any(|g| g.w == W::one());
                        let text =
                            FieldNamer::default().annotate(prog, &format!("{name} {:?}", key.1));
                        *inputs.entry(text).or_default() |= sure;
                    }
                }
            }
            let name = names.into_iter().next().unwrap_or("no function");
            let more = inputs.len().saturating_sub(INPUTS);
            let text = match inputs.is_empty() {
                true => "NOTHING".to_string(),
                false => {
                    let some = inputs
                        .iter()
                        .take(INPUTS)
                        .map(|(t, sure)| format!("{t}{}", if *sure { "" } else { " (guess)" }));
                    let rest = (more > 0).then(|| format!("and {more} more"));
                    some.chain(rest).collect::<Vec<_>>().join("; ")
                }
            };
            out.push(format!("  {name} ({}:{}): {text}", place.file, place.line));
        }
    }
    out
}
