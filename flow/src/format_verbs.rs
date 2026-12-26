//! Operands that a format call prints without their data.
//!
//! The text of a format call says how each operand is printed. `%T` prints
//! the name of the type, `%p` an address: the data of the operand does not
//! reach the text. A frontend can say this itself. This step is for facts
//! that do not say it: it reads the text and takes the operand out.
//!
//! The facts of such a call: a fresh list, one store for each operand in the
//! order of the operands, a slice of the list, the call. A call is changed
//! only when all this is there: the callee is a function without a body whose
//! name ends with `f`, the text is one constant, the list has no other use,
//! and the text has one verb for each store. Then the store of the operand
//! gets the text itself, which holds no data.

use crate::ir::{Callee, Program};
use crate::proto::{content::C, DeriveHow, NodeKind, Op};

/// The verb of each operand, in order. None: the text picks its operands in
/// another way (`%[2]d`, `%*d`), or it ends inside a verb.
fn verbs(text: &str) -> Option<Vec<char>> {
    let mut out = Vec::new();
    let mut it = text.chars();
    while let Some(c) = it.next() {
        if c != '%' {
            continue;
        }
        loop {
            match it.next()? {
                '%' => break,
                '+' | '-' | '#' | ' ' | '.' | '0'..='9' => {}
                '*' | '[' => return None,
                verb => {
                    out.push(verb);
                    break;
                }
            }
        }
    }
    Some(out)
}

/// Takes the operands out that are printed by `%T` only. Returns
/// how many.
pub fn drop_type_only(prog: &mut Program) -> u64 {
    let mut edits: Vec<(usize, usize, u32)> = Vec::new();
    for (fi, f) in prog.funcs.iter().enumerate() {
        let steps = &f.flow.steps;
        for (si, s) in f.flow.sites.iter().enumerate() {
            let [.., text, list] = s.args[..] else {
                continue;
            };
            let t = &f.flow.nodes[text as usize];
            if t.kind() != NodeKind::NodeConst || !is_format_call(prog, fi, si) {
                continue;
            }
            let Some(verbs) = verbs(&prog.consts[t.const_text as usize]) else {
                continue;
            };
            if !verbs.contains(&'T') {
                continue;
            }
            // the list of the operands: one slice of one fresh list
            let into = |n: u32| steps.iter().filter(move |x| x.to == n);
            let mut slices = into(list);
            let (Some(slice), None) = (slices.next(), slices.next()) else {
                continue;
            };
            if slice.op() != Op::Derive || slice.how() != DeriveHow::DeriveSlice {
                continue;
            }
            let fresh = slice.from;
            let alone = steps.iter().filter(|x| x.from == fresh).count() == 1
                && steps.iter().all(|x| x.from != list)
                && f.flow
                    .sites
                    .iter()
                    .map(|x| x.args.iter().filter(|&&a| a == list || a == fresh).count())
                    .sum::<usize>()
                    == 1;
            let stores: Vec<usize> = (0..steps.len()).filter(|&k| steps[k].to == fresh).collect();
            let fits = stores.len() == verbs.len()
                && stores.iter().all(|&k| {
                    steps[k].op() == Op::Store
                        && matches!(
                            steps[k].content.as_ref().and_then(|c| c.c.as_ref()),
                            Some(C::Element(_))
                        )
                });
            if alone && fits {
                edits.extend(
                    stores
                        .iter()
                        .zip(&verbs)
                        .filter(|(_, &v)| v == 'T')
                        .map(|(&k, _)| (fi, k, text)),
                );
            }
        }
    }
    let n = edits.len() as u64;
    for (fi, k, text) in edits {
        prog.funcs[fi].flow.steps[k].from = text;
    }
    n
}

/// A call of a function without a body whose name ends with `f`.
fn is_format_call(prog: &Program, fi: usize, si: usize) -> bool {
    let c = &prog.funcs[fi].sites[si].candidates;
    let with_body = |c: Callee| matches!(c, Callee::Func(g) if prog.funcs[g as usize].has_body());
    !c.is_empty()
        && c.iter()
            .all(|c| prog.callee_name(c.callee).ends_with('f') && !with_body(c.callee))
}
