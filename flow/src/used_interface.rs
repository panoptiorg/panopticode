//! The interface that the code uses, for a method that another one declares.
//!
//! An interface can take its methods from other interfaces: `io.ReadCloser` has
//! the `Read` of `io.Reader`. The facts name the method after the interface that
//! declares it. A rule can name either of the two, so it still counts when a new
//! version of a library moves its methods into a smaller interface.

use crate::catalog::Catalog;
use crate::ir::{Func, Program};
use crate::proto::TypeClass;

/// Gives each interface call the name after the interface that the code uses,
/// when a rule has this name and none has the name after the other interface.
/// It runs before all steps that ask for the rules of a call. Returns the number
/// of calls.
pub fn name_calls(prog: &mut Program, cat: &Catalog) -> u64 {
    let mut todo: Vec<(usize, usize, String)> = Vec::new();
    for (fi, f) in prog.funcs.iter().enumerate() {
        for si in 0..f.sites.len() {
            let Some((declared, used)) = names(prog, f, si) else {
                continue;
            };
            if !cat.names_callee(declared) && cat.names_callee(&used) {
                todo.push((fi, si, used));
            }
        }
    }
    let n = todo.len() as u64;
    for (fi, si, used) in todo {
        prog.funcs[fi].sites[si].interface_method = Some(used);
    }
    n
}

/// The two names of the method of an interface call, when they are not equal:
/// after the interface that declares it, and after the type of the receiver.
fn names<'a>(prog: &'a Program, f: &'a Func, site: usize) -> Option<(&'a str, String)> {
    let declared = f.sites[site].interface_method.as_deref()?;
    let call = &f.flow.sites[site];
    let receiver = call.args.first().filter(|_| call.has_receiver)?;
    let receiver = &f.flow.nodes[*receiver as usize];
    if receiver.type_class() != TypeClass::TypeInterface || receiver.r#type == 0 {
        return None;
    }
    let (interface, method) = declared.strip_prefix('(')?.rsplit_once(").")?;
    let used = &prog.types[receiver.r#type as usize];
    (interface != used).then(|| (declared, format!("({used}).{method}")))
}
