//! The parts of a request or an answer: where the code holds them, and where they are on the wire.
//!
//! Two services of different languages have different names for one value. `req.body.note` of an Express handler and
//! the field `Note` of a Go struct with the tag `json:"note"` are both `body.note` on the wire. So a join compares the
//! places on the wire: the kind of the place (`body`, `query`, ...), then the names of JSON, of the form or of the query.
//! Requests of gRPC have field numbers in place of names (see `contract`).

use super::contract::fields_of;
use super::methods::Methods;
use super::wires::{decode, WHOLE};
use flow::proto::{content::C, Content, FlowFunction, FlowPackage, MessagePart, Op};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// A part of a request or of an answer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Part {
    /// The number of the parameter, of the argument or of the result that holds the part
    pub at: u32,
    /// The steps from there to the part, as a rule file writes them: `<object#body>`, `[]`, `["name"]`
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<String>,
    /// The type that owns the fields of the part. Empty: not known
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ty: String,
    /// `body`, `query`, `path`, `headers`, `args`, `data`, `value`, `key`. Empty: not known
    pub place: String,
    /// The names on the wire from the place to the part
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
    /// The contract, when it is not the one of the call
    #[serde(skip_serializing_if = "String::is_empty")]
    pub contract: String,
    /// The steps to the values that the function with the call puts into the part: `{text: note}`
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub inside: Vec<Vec<String>>,
}

/// A value on the wire.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Wire {
    /// The place and the names, joined with points: `body.note`. `WHOLE` when the place is not known
    pub path: String,
    /// The same for a reader. Empty for `WHOLE`
    pub shown: String,
}

/// A place in the code that holds a value of the wire.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Held {
    /// The number of the parameter, of the argument or of the result
    pub at: u32,
    pub path: Vec<String>,
    pub wire: Wire,
}

/// The longest path of a rule: more names do not make a join better, and each one is a rule.
const STEPS: usize = 4;

impl Part {
    pub fn new(p: &FlowPackage, part: &MessagePart) -> Part {
        let text = |i: u32| p.strings.get(i as usize).cloned().unwrap_or_default();
        Part {
            at: part.param,
            path: part.path.iter().map(|c| step(p, c)).collect(),
            ty: p
                .types
                .get(part.r#type as usize)
                .cloned()
                .unwrap_or_default(),
            place: text(part.place),
            names: part.names.iter().map(|&i| text(i)).collect(),
            contract: text(part.contract),
            inside: Vec::new(),
        }
    }

    /// The same for an argument of a call: the node `value` of the function.
    pub fn of_argument(p: &FlowPackage, f: &FlowFunction, value: u32, part: &MessagePart) -> Part {
        let mut out = Part::new(p, part);
        let mut stored = Vec::new();
        put_into(p, f, value, &mut Vec::new(), &mut stored);
        let below = stored.iter().filter_map(|steps| {
            let (above, rest) = steps.split_at_checked(out.path.len())?;
            (above == out.path && !rest.is_empty()).then(|| rest.to_vec())
        });
        out.inside = below.collect();
        out
    }

    /// The part itself on the wire, and the value with these names in it.
    pub fn wire(&self, below: &[String]) -> Wire {
        if self.place.is_empty() {
            return Wire {
                path: WHOLE.into(),
                shown: String::new(),
            };
        }
        let names = [self.names.as_slice(), below].concat();
        let place = std::iter::once(&self.place);
        let all: Vec<&str> = place.chain(&names).map(String::as_str).collect();
        let kept: Vec<String> = all.iter().map(|name| in_path(name)).collect();
        Wire {
            path: kept.join("."),
            shown: all.join(".").replace('|', "/"),
        }
    }
}

/// A name in a path of a wire: a point stands between two names, and `|` between the parts of a sink class.
fn in_path(name: &str) -> String {
    let name = name.replace('%', "%25").replace('.', "%2E");
    name.replace('|', "%7C").replace('*', "%2A")
}

/// How many values of one object a call names.
const MOST_VALUES: usize = 100;

/// Finds the values that the steps of the function put into the object `value`, also inside of its objects.
fn put_into(
    p: &FlowPackage,
    f: &FlowFunction,
    value: u32,
    way: &mut Vec<String>,
    out: &mut Vec<Vec<String>>,
) {
    if way.len() >= STEPS {
        return;
    }
    // the other names of the same object
    let mut names = vec![value];
    let mut next = 0;
    while let Some(&name) = names.get(next) {
        next += 1;
        let copies = f
            .steps
            .iter()
            .filter(|s| s.op() == Op::Copy && s.to == name);
        let same = f
            .same
            .iter()
            .filter_map(|s| match (s.a == name, s.b == name) {
                (true, _) => Some(s.b),
                (_, true) => Some(s.a),
                _ => None,
            });
        for other in copies.map(|s| s.from).chain(same) {
            if !names.contains(&other) {
                names.push(other);
            }
        }
    }
    let stores = f.steps.iter().filter(|s| s.op() == Op::Store);
    for store in stores.filter(|s| names.contains(&s.to)) {
        let Some(content) = &store.content else {
            continue;
        };
        way.push(step(p, content));
        if out.len() < MOST_VALUES && !out.contains(way) {
            out.push(way.clone());
            put_into(p, f, store.from, way, out);
        }
        way.pop();
    }
}

/// A step of the facts, as a rule file writes it.
fn step(p: &FlowPackage, content: &Content) -> String {
    let of = |table: &[String], i: u32| table.get(i as usize).cloned().unwrap_or_default();
    match content.c.as_ref() {
        Some(C::Field(i)) => {
            let field = p.fields.get(*i as usize).cloned().unwrap_or_default();
            format!("<{}#{}>", of(&p.types, field.owner_type), field.name)
        }
        Some(C::Element(_)) => "[]".into(),
        Some(C::MapValue(_)) => "{}".into(),
        Some(C::MapValueAt(i)) => key_step(&of(&p.consts, *i)),
        Some(C::MapKey(_)) => "{key}".into(),
        Some(C::Deref(_)) => "^".into(),
        _ => "?".into(),
    }
}

/// The value under a constant key of a map.
fn key_step(key: &str) -> String {
    format!("[\"{key}\"]")
}

/// The steps of an access path of the engine (`f<type>%2E<field>.[].{kname}`), as a rule file writes them.
pub fn steps_of(path: &str) -> Vec<String> {
    let of = |token: &str| {
        if let Some(field) = token.strip_prefix('f') {
            let field = decode(field);
            let (owner, name) = field.rsplit_once(['.', '#']).unwrap_or(("", &field));
            return format!("<{owner}#{name}>");
        }
        match token.strip_prefix("{k").and_then(|t| t.strip_suffix('}')) {
            Some("ey") => token.to_string(),
            Some(key) if !key.starts_with('$') => key_step(&decode(key)),
            _ => token.to_string(),
        }
    };
    let tokens = path.split('.').filter(|token| !token.is_empty());
    tokens.map(of).collect()
}

/// Can the two steps lead to one value?
fn meet(a: &str, b: &str) -> bool {
    let is_value = |step: &str| step == "{}" || step == "[]" || step.starts_with('[');
    a == b || a == "?" || b == "?" || is_value(a) && is_value(b) && (a == "{}" || b == "{}")
}

/// The names of the wire on these steps. They end at the first step without a known name.
fn names_on(m: &Methods, steps: &[String]) -> Vec<String> {
    let mut names = Vec::new();
    for step in steps {
        if let Some((ty, field)) = field_step(step) {
            match name_of(m, ty, field) {
                Name::Is(name) => names.push(name),
                Name::OfParent => {}
                Name::None => break,
            }
        } else if let Some(key) = step.strip_prefix("[\"").and_then(|s| s.strip_suffix("\"]")) {
            // the place in a list is no name
            if !key.bytes().all(|b| b.is_ascii_digit()) {
                names.push(key.to_string());
            }
        } else if !matches!(step.as_str(), "[]" | "^") {
            break;
        }
    }
    names
}

fn field_step(step: &str) -> Option<(&str, &str)> {
    let inner = step.strip_prefix('<')?.strip_suffix('>')?;
    inner.rsplit_once('#')
}

enum Name {
    Is(String),
    /// The fields of the value stand in the place of the field
    OfParent,
    /// The field does not go over the wire
    None,
}

fn name_of(m: &Methods, ty: &str, field: &str) -> Name {
    let wire = m.fields.get(ty).and_then(|fields| fields.get(field));
    named(wire.map_or("", String::as_str), field)
}

/// `wire`: as `FieldDef.wire` in the facts.
fn named(wire: &str, field: &str) -> Name {
    match wire.strip_prefix("json:") {
        Some("*") => Name::OfParent,
        Some("") => Name::None,
        Some(name) => Name::Is(name.to_string()),
        None => Name::Is(field.to_string()),
    }
}

/// The values on the wire that a value of the code is, or is a part of. `at` and `steps`: where the code has it.
/// A value above the parts holds all of them.
pub fn wires(m: &Methods, parts: &[Part], at: u32, steps: &[String]) -> Vec<Wire> {
    let here = |part: &&Part| {
        part.at == at
            && part
                .path
                .iter()
                .zip(steps)
                .all(|(part, step)| meet(part, step))
    };
    let parts: Vec<&Part> = parts.iter().filter(here).collect();
    let holding = parts.iter().filter(|part| part.path.len() <= steps.len());
    let mut out: Vec<Wire> = match holding.clone().map(|part| part.path.len()).max() {
        Some(longest) => holding
            .filter(|part| part.path.len() == longest)
            .map(|part| part.wire(&names_on(m, &steps[longest..])))
            .collect(),
        None => parts.iter().map(|part| part.wire(&[])).collect(),
    };
    if out.is_empty() || out.iter().any(|wire| wire.path == WHOLE) {
        out = vec![Part::default().wire(&[])];
    }
    out.sort();
    out.dedup();
    out
}

/// The values on the wire that are lists, as the steps of a path through the part show it. No name on the wire tells
/// that a value is in a list, and a side without types does not know it.
pub fn lists_on(m: &Methods, part: &Part, steps: &[String]) -> BTreeSet<String> {
    let is_place = |step: &String| {
        let key = step.strip_prefix("[\"").and_then(|s| s.strip_suffix("\"]"));
        step == "[]" || key.is_some_and(|key| key.bytes().all(|b| b.is_ascii_digit()))
    };
    let places = (0..steps.len()).filter(|&i| is_place(&steps[i]));
    places
        .map(|i| part.wire(&names_on(m, &steps[..i])).path)
        .collect()
}

/// The values of a request that have a known place in the code: the parts, and the fields of their types.
pub fn known(m: &Methods, parts: &[Part]) -> Vec<Held> {
    let mut out: Vec<Held> = Vec::new();
    for part in parts {
        let mut add = |path: Vec<String>, names: &[String]| {
            let held = Held {
                at: part.at,
                path,
                wire: part.wire(names),
            };
            if !out.contains(&held) {
                out.push(held);
            }
        };
        add(part.path.clone(), &[]);
        for steps in &part.inside {
            let names = names_on(m, steps);
            if !names.is_empty() && part.path.len() + steps.len() <= STEPS {
                add([part.path.as_slice(), steps.as_slice()].concat(), &names);
            }
        }
        for field in fields_of(m, part.ty.trim_start_matches('*')) {
            let steps = steps_in(&field.rule);
            // a field that does not go over the wire has no name of its own
            let is_sent = |step: &String| match field_step(step) {
                Some((ty, name)) => !matches!(name_of(m, ty, name), Name::None),
                None => true,
            };
            let names = names_on(m, &steps);
            let is_named = steps.iter().all(is_sent) && !names.is_empty();
            if is_named && part.path.len() + steps.len() <= STEPS {
                add([part.path.as_slice(), steps.as_slice()].concat(), &names);
            }
        }
    }
    out
}

/// The steps of a path in a rule file. The name of a type can have points.
fn steps_in(rule: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut step = String::new();
    for c in rule.chars() {
        if c == '.' && !step.starts_with('<') {
            out.extend((!step.is_empty()).then(|| std::mem::take(&mut step)));
            continue;
        }
        step.push(c);
        if c == '>' {
            out.push(std::mem::take(&mut step));
        }
    }
    out.extend((!step.is_empty()).then_some(step));
    out
}

/// The places in the code that hold the value `wire` of the other side, and whether each one is exactly this value.
/// Else it is a larger part.
/// `lists`: the values that the other side makes as lists (see `lists_on`).
pub fn places(
    m: &Methods,
    parts: &[Part],
    wire: &str,
    lists: &BTreeSet<String>,
) -> Vec<(Held, bool)> {
    let known = known(m, parts);
    if wire == WHOLE {
        return known.into_iter().map(|held| (held, false)).collect();
    }
    let same: Vec<(Held, bool)> = known
        .iter()
        .filter(|held| held.wire.path == wire)
        .map(|held| (held.clone(), true))
        .collect();
    if !same.is_empty() {
        return same;
    }
    // the parts around the value; the names below one of them make a longer path when all objects have one owner
    let around =
        |held: &&Held| held.wire.path != WHOLE && super::wires::under(wire, &held.wire.path);
    let longest = known
        .iter()
        .filter(around)
        .map(|held| held.wire.path.len())
        .max();
    let mut out: Vec<(Held, bool)> = match longest {
        Some(longest) => known
            .iter()
            .filter(around)
            .filter(|held| held.wire.path.len() == longest)
            .map(|held| below(m, parts, held, wire, lists))
            .collect(),
        None => Vec::new(),
    };
    // the value is larger than the parts here: each of them is in it
    let inside = |held: &&Held| super::wires::under(&held.wire.path, wire);
    if out.is_empty() {
        out.extend(
            known
                .iter()
                .filter(inside)
                .map(|held| (held.clone(), false)),
        );
    }
    let unknown = |held: &&Held| held.wire.path == WHOLE;
    out.extend(
        known
            .iter()
            .filter(unknown)
            .map(|held| (held.clone(), false)),
    );
    out
}

/// The place of the value `wire` inside of the part `held`, when the owner of the fields says it.
fn below(
    m: &Methods,
    parts: &[Part],
    held: &Held,
    wire: &str,
    lists: &BTreeSet<String>,
) -> (Held, bool) {
    let part = parts
        .iter()
        .find(|part| part.at == held.at && part.path == held.path && !part.ty.is_empty());
    let names = wire[held.wire.path.len()..].split('.').skip(1);
    let owner = part.map_or("", |part| part.ty.trim_start_matches('*'));
    if owner.is_empty() || m.fields.contains_key(owner) {
        return (held.clone(), false);
    }
    let mut path = held.path.clone();
    let mut names = names.peekable();
    let mut above = held.wire.path.clone();
    while path.len() < STEPS {
        let Some(name) = names.peek() else { break };
        if lists.contains(&above) {
            path.push("{}".into());
            if path.len() == STEPS {
                break;
            }
        }
        path.push(format!("<{owner}#{}>", decode(name)));
        above = format!("{above}.{name}");
        names.next();
    }
    let is_all = names.peek().is_none();
    let held = Held {
        at: held.at,
        path,
        wire: held.wire.clone(),
    };
    (held, is_all)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(at: u32, path: &[&str], ty: &str, place: &str, names: &[&str]) -> Part {
        let list = |texts: &[&str]| texts.iter().map(|t| t.to_string()).collect();
        Part {
            at,
            path: list(path),
            ty: ty.into(),
            place: place.into(),
            names: list(names),
            ..Part::default()
        }
    }

    fn methods() -> Methods {
        let json = r#"{"fields": {"a.User": {"Name": "json:name", "Home": "json:home", "Base": "json:*", "Hash": "json:"},
                                  "a.Home": {"City": "json:city"}, "a.Base": {"ID": "json:id"}},
                       "types": {"a.User": {"Name": "string", "Home": "*a.Home", "Base": "a.Base", "Hash": "string"},
                                 "a.Home": {"City": "string"}, "a.Base": {"ID": "string"}}}"#;
        serde_json::from_str(json).unwrap()
    }

    fn paths(wires: Vec<Wire>) -> Vec<String> {
        wires.into_iter().map(|w| w.path).collect()
    }

    #[test]
    fn a_path_of_the_engine_is_a_path_of_the_wire() {
        let m = methods();
        let parts = [
            part(0, &["<object#body>"], "object", "body", &[]),
            part(0, &["<object#query>"], "object", "query", &[]),
        ];
        let read = |path: &str| paths(wires(&m, &parts, 0, &steps_of(path)));
        assert_eq!(read("fobject%2Ebody.fobject%2Enote"), ["body.note"]);
        assert_eq!(read("fobject%2Equery.{ka%2Eb}"), ["query.a%2Eb"]);
        assert_eq!(
            read("fobject%2Ebody.fobject%2Elist.{k0}.fobject%2Eid"),
            ["body.list.id"]
        );
        assert_eq!(read("fobject%2Ebody.{}.fobject%2Eid"), ["body"]);
        // the whole parameter holds both parts
        assert_eq!(read(""), ["body", "query"]);
        // another part, and another parameter
        assert_eq!(read("fobject%2Eip"), [WHOLE]);
        assert_eq!(paths(wires(&m, &parts, 1, &[])), [WHOLE]);
    }

    #[test]
    fn a_tag_gives_the_name_and_an_embedded_struct_has_none() {
        let m = methods();
        let parts = [part(1, &[], "*a.User", "args", &["input"])];
        let read = |steps: &[&str]| {
            let steps: Vec<String> = steps.iter().map(|s| s.to_string()).collect();
            paths(wires(&m, &parts, 1, &steps))
        };
        assert_eq!(
            read(&["<a.User#Home>", "<a.Home#City>"]),
            ["args.input.home.city"]
        );
        assert_eq!(read(&["<a.User#Base>", "<a.Base#ID>"]), ["args.input.id"]);
        assert_eq!(read(&["<a.User#Hash>"]), ["args.input"]);
        assert_eq!(read(&["<a.Other#Text>"]), ["args.input.Text"]);
        let known: Vec<String> = known(&m, &parts).into_iter().map(|h| h.wire.path).collect();
        let want = ["", ".id", ".home", ".home.city", ".name"].map(|n| format!("args.input{n}"));
        for name in &want {
            assert!(known.contains(name), "{name}: {known:?}");
        }
        assert_eq!(known.len(), want.len(), "{known:?}");
    }

    #[test]
    fn two_places_of_one_part_are_two_values() {
        let parts = [
            part(1, &["<http.Request#URL>"], "", "path", &[]),
            part(1, &["<http.Request#URL>"], "", "query", &[]),
            part(1, &["<http.Request#Body>"], "", "body", &[]),
        ];
        let read = |path: &str| paths(wires(&methods(), &parts, 1, &steps_of(path)));
        assert_eq!(read("fhttp%2ERequest%2EURL"), ["path", "query"]);
        assert_eq!(read("fhttp%2ERequest%2EBody"), ["body"]);
    }

    #[test]
    fn a_value_of_the_other_side_has_a_place_here() {
        let m = methods();
        let place = |parts: &[Part], wire: &str| -> Vec<(String, bool)> {
            let found = places(&m, parts, wire, &BTreeSet::new()).into_iter();
            found
                .map(|(held, exact)| (held.path.join("."), exact))
                .collect()
        };
        let one = |path: &str, exact: bool| vec![(path.to_string(), exact)];
        let typed = [part(0, &[], "a.User", "body", &[])];
        assert_eq!(
            place(&typed, "body.home.city"),
            one("<a.User#Home>.<a.Home#City>", true)
        );
        assert_eq!(place(&typed, "body.other"), one("", false));
        assert_eq!(place(&typed, "query.name"), []);
        let object = [part(0, &["<object#data>"], "object", "body", &[])];
        assert_eq!(
            place(&object, "body.a.b"),
            one("<object#data>.<object#a>.<object#b>", true)
        );
        assert_eq!(
            place(&object, "body.a.b.c.d"),
            one("<object#data>.<object#a>.<object#b>.<object#c>", false)
        );
        let text = [part(0, &["<http.Response#Body>"], "", "body", &[])];
        assert_eq!(place(&text, "body.a"), one("<http.Response#Body>", false));
        assert_eq!(place(&text, WHOLE), one("<http.Response#Body>", false));
    }

    #[test]
    fn a_list_of_the_other_side_is_a_list_here() {
        let steps = |all: &[&str]| all.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let sent = part(0, &[], "", "body", &[]);
        let m = methods();
        let lists = lists_on(&m, &sent, &steps(&["<a#books>", "[\"0\"]", "<a#title>"]));
        assert_eq!(lists, BTreeSet::from(["body.books".to_string()]));
        let answer = [part(0, &["<object#data>"], "object", "body", &[])];
        let found = places(&m, &answer, "body.books.title", &lists);
        let path = ["<object#data>", "<object#books>", "{}", "<object#title>"];
        assert_eq!(found[0].0.path, steps(&path));
    }

    #[test]
    fn a_name_with_a_point_is_one_name() {
        let p = part(0, &[], "", "headers", &["x.y|z"]);
        assert_eq!(p.wire(&[]).path, "headers.x%2Ey%7Cz");
        assert_eq!(p.wire(&[]).shown, "headers.x.y/z");
    }
}
