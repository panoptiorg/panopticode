//! Finds the starts of the old version of a service again in the new one.
//!
//! The name of a TypeScript function has the path of its file, and a function without a name has only a number. So a
//! moved file or one more handler gives other names to starts that are the same for a caller.

use super::names::{address, in_file, is_nameless, without_numbers};
use super::results::Service;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A function where data comes in.
struct Start<'s> {
    function: &'s str,
    addresses: BTreeSet<String>,
    file: &'s str,
    line: u32,
}

/// The starts with a file in their name. All others keep their name when their code moves.
fn starts(service: &Service) -> Vec<Start<'_>> {
    let mut found: BTreeMap<&str, Start> = BTreeMap::new();
    for entry in &service.methods.entries {
        let Some((file, _)) = in_file(&entry.func) else {
            continue;
        };
        let start = found.entry(&entry.func).or_insert_with(|| Start {
            function: &entry.func,
            addresses: BTreeSet::new(),
            file,
            line: entry.line,
        });
        start.addresses.extend(address(&entry.contract));
    }
    let mut starts: Vec<Start> = found.into_values().collect();
    starts.sort_by_key(|s| (s.file, s.line));
    starts
}

/// Old name -> new name of each start that has another name now. `renamed`: old path -> new path of the moved files.
pub fn new_names<'s>(
    old: &'s Service,
    new: &'s Service,
    renamed: &BTreeMap<String, String>,
) -> HashMap<&'s str, &'s str> {
    let file = |s: &Start| {
        renamed
            .get(s.file)
            .map_or(s.file, String::as_str)
            .to_string()
    };
    let own_name = |s: &Start| {
        let name = in_file(s.function).map_or("", |(_, name)| without_numbers(name));
        name.to_string()
    };
    let has_address = |s: &Start| !s.addresses.is_empty();
    // the surest sign first
    type Sign<'a> = Box<dyn Fn(&Start, bool) -> Option<String> + 'a>;
    let path = |s: &Start, is_old: bool| match is_old {
        true => file(s),
        false => s.file.to_string(),
    };
    let signs: [Sign; 5] = [
        // the same function. The number of one without a name says nothing when the address is another one
        Box::new(|s, _| {
            let address = is_nameless(s.function).then(|| format!("{:?}", s.addresses));
            Some(format!("{} {}", s.function, address.unwrap_or_default()))
        }),
        Box::new(|s, is_old| {
            has_address(s).then(|| format!("{} {:?} {}", path(s, is_old), s.addresses, own_name(s)))
        }),
        Box::new(|s, is_old| {
            has_address(s).then(|| format!("{} {:?}", path(s, is_old), s.addresses))
        }),
        Box::new(|s, _| has_address(s).then(|| format!("{:?}", s.addresses))),
        // the same name in a moved file, or the next function without a name in the same file
        Box::new(|s, is_old| {
            (!has_address(s)).then(|| format!("{} {}", path(s, is_old), own_name(s)))
        }),
    ];
    let (mut old, mut new) = (starts(old), starts(new));
    let mut names = HashMap::new();
    for sign in &signs {
        let mut known: HashMap<String, Vec<&'s str>> = HashMap::new();
        for start in &new {
            if let Some(sign) = sign(start, false) {
                known.entry(sign).or_default().push(start.function);
            }
        }
        old.retain(|start| {
            let same = sign(start, true).and_then(|sign| known.get_mut(&sign));
            let Some(same) = same.filter(|same| !same.is_empty()) else {
                return true;
            };
            names.insert(start.function, same.remove(0));
            false
        });
        let taken: BTreeSet<&str> = names.values().copied().collect();
        new.retain(|start| !taken.contains(start.function));
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::methods::{Entry, Methods};
    use crate::scan::results::ScanNote;

    fn service(entries: &[(&str, &str)]) -> Service {
        let entry = |(line, (func, contract)): (usize, &(&str, &str))| Entry {
            func: func.to_string(),
            line: line as u32 + 1,
            kind: "http".into(),
            contract: contract.to_string(),
            ..Entry::default()
        };
        Service {
            name: "web".into(),
            scan: ScanNote::default(),
            methods: Methods {
                entries: entries.iter().enumerate().map(entry).collect(),
                ..Methods::default()
            },
            findings: Vec::new(),
            hops: Vec::new(),
            routes: Vec::new(),
            others: Vec::new(),
            always: BTreeSet::new(),
        }
    }

    fn names(
        old: &[(&str, &str)],
        new: &[(&str, &str)],
        renamed: &[(&str, &str)],
    ) -> BTreeMap<String, String> {
        let renamed = renamed.iter().map(|(a, b)| (a.to_string(), b.to_string()));
        let (old, new) = (service(old), service(new));
        let found = new_names(&old, &new, &renamed.collect());
        let found = found.into_iter();
        found.map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    fn expect(found: &BTreeMap<String, String>, pairs: &[(&str, &str)]) {
        let found: Vec<(&str, &str)> = found.iter().map(|(a, b)| (&**a, &**b)).collect();
        assert_eq!(found, pairs);
    }

    #[test]
    fn a_new_handler_does_not_change_the_others() {
        let old = [
            ("a.ts:$1", "http:GET /a"),
            ("a.ts:$2", "http:GET /b"),
            ("a.ts:$3", ""),
        ];
        let new = [
            ("a.ts:$1", "http:GET /new"),
            ("a.ts:$2", "http:GET /a"),
            ("a.ts:$3", "http:GET /b"),
            ("a.ts:$4", ""),
        ];
        expect(
            &names(&old, &new, &[]),
            &[
                ("a.ts:$1", "a.ts:$2"),
                ("a.ts:$2", "a.ts:$3"),
                ("a.ts:$3", "a.ts:$4"),
            ],
        );
    }

    #[test]
    fn a_moved_file_and_a_new_function_name() {
        let old = [
            ("a.ts:list", "http:GET /a"),
            ("a.ts:check", ""),
            ("b.ts:gone", ""),
        ];
        let new = [
            ("src/a.ts:findAll", "http:GET /a"),
            ("src/a.ts:check", ""),
            ("b.ts:other", ""),
        ];
        expect(
            &names(&old, &new, &[("a.ts", "src/a.ts")]),
            &[
                ("a.ts:check", "src/a.ts:check"),
                ("a.ts:list", "src/a.ts:findAll"),
            ],
        );
    }

    #[test]
    fn a_named_function_stays_the_same_at_another_address() {
        let (old, new) = (
            [("a.ts:list", "http:GET /a")],
            [("a.ts:list", "http:GET /b")],
        );
        expect(&names(&old, &new, &[]), &[("a.ts:list", "a.ts:list")]);
    }

    #[test]
    fn a_name_of_go_has_no_file() {
        let go = [("(*example.com/a.T).M", "7b5add")];
        expect(&names(&go, &go, &[]), &[]);
    }
}
