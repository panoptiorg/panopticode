//! Names of contracts: the generated client and server of a gRPC method, and the fields of a message.
//!
//! The name of a contract is the full name of the method, as a gRPC program sends it: `/<package>.<Service>/<Method>`.
//! Both sides of a call have it, so it joins them. Code that a tool made without the full name gives only a name with
//! the Go package, `<go package>.<Service>/<Method>`, and its hash is the key. Two APIs can have the same Go package
//! name, for example `v1`.

use super::methods::{Call, Methods};
use crate::ids::{hash_parts, hex};
use regex::Regex;
use std::sync::LazyLock;

static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\w+\.\w+/\w+$").unwrap());
static CLIENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\(?\*?(.*)\.(\w+)Client\)?\.(\w+)$").unwrap());

/// Is it the full name of a gRPC method, or the key of one? They are the same text.
pub fn is_full(name: &str) -> bool {
    name.starts_with('/')
}

/// `http`, `graphql` or `kafka`: the contracts whose text is the same on both sides, or fits to the other one (see `joins`).
/// `None`: gRPC.
pub fn kind(name: &str) -> Option<&'static str> {
    flow::contract::kind(name)
}

/// The join key of a contract, the same on the client side and on the server side.
///
/// `h.<key>.<text>` is the name of a contract whose server is known, but no client says its name.
pub fn key(name: &str) -> String {
    if is_full(name) || kind(name).is_some() {
        return name.to_string();
    }
    match name.strip_prefix("h.").and_then(|rest| rest.get(..64)) {
        Some(key) => key.to_string(),
        None => hex(&hash_parts(&[b"", b"", name.as_bytes(), b"grpc"])),
    }
}

/// The contract of a call, by the name of the callee. The frontend writes the name itself where it is sure of the
/// call. A method of a generated client `(path/pkg.XClient).M` gives `pkg.X/M`.
pub fn of_callee(callee: &str) -> Option<String> {
    if NAME.is_match(callee) {
        return Some(callee.to_string());
    }
    let m = CLIENT.captures(callee)?;
    let package = m[1].rsplit('/').next().unwrap_or("").replace('-', "_");
    Some(format!("{package}.{}/{}", &m[2], &m[3]))
}

/// The contract that a rule names as a function: the rows for the answers of other services have it. `None`: a function
/// of a library.
pub fn of_rule(function: &str) -> Option<String> {
    if let (_, Some(contract)) = flow::contract::split(function) {
        return kind(contract).map(|_| contract.to_string());
    }
    let is_contract = is_full(function) || function.starts_with("h.") || NAME.is_match(function);
    is_contract.then(|| function.to_string())
}

/// The contract of a call: the name that the frontend or `links` gave it, else by the name of the callee.
pub fn of_call(call: &Call) -> Option<String> {
    call.name.clone().or_else(|| of_callee(&call.callee))
}

/// The type inside of pointers and slices, and the steps through the slices as a rule file writes them (`.[]`).
pub fn base(mut ty: &str) -> (&str, String) {
    let mut steps = String::new();
    loop {
        if let Some(rest) = ty.strip_prefix('*') {
            ty = rest;
        } else if let Some(rest) = ty.strip_prefix("[]") {
            ty = rest;
            steps.push_str(".[]");
        } else {
            return (ty, steps);
        }
    }
}

/// One field of a message, also inside of its messages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldPath {
    /// The field numbers of the contract: `3.1`
    pub wire: String,
    /// The names of the fields: `customer.email`
    pub name: String,
    /// The path as a rule file writes it: `<acme.com/pb.Order#Customer>.<acme.com/pb.Customer#Email>`
    pub rule: String,
}

/// How deep `fields_of` looks into nested messages.
const DEPTH: usize = 3;
/// How many steps (fields and slice elements) a path in a rule file has at most.
const STEPS: usize = 4;

/// The fields of the message `ty`, also inside of its messages.
pub fn fields_of(m: &Methods, ty: &str) -> Vec<FieldPath> {
    fields_below(m, ty, DEPTH, STEPS, &mut Vec::new())
}

fn fields_below<'m>(
    m: &'m Methods,
    ty: &'m str,
    depth: usize,
    steps: usize,
    above: &mut Vec<&'m str>,
) -> Vec<FieldPath> {
    let mut out = Vec::new();
    let Some(fields) = m.fields.get(ty) else {
        return out;
    };
    if depth == 0 || above.contains(&ty) {
        return out;
    }
    let mut add = |wire: &str, name: &str, rule: String, field_type: Option<&'m String>| {
        out.push(FieldPath {
            wire: wire.into(),
            name: name.into(),
            rule: rule.clone(),
        });
        let (inner, slices) = base(field_type.map_or("", String::as_str));
        let is_message = m
            .fields
            .get(inner)
            .is_some_and(|f| f.values().any(|w| !w.is_empty()));
        let used = 1 + slices.matches('[').count();
        if !is_message || steps < used {
            return;
        }
        above.push(ty);
        for f in fields_below(m, inner, depth - 1, steps - used, above) {
            let rule = format!("{rule}{slices}.{}", f.rule);
            if rule.matches('<').count() + rule.matches("[]").count() <= steps {
                out.push(FieldPath {
                    wire: format!("{wire}.{}", f.wire),
                    name: format!("{name}.{}", f.name),
                    rule,
                });
            }
        }
        above.pop();
    };
    let type_of = |owner: &str, field: &str| m.types.get(owner).and_then(|t| t.get(field));
    for (name, wire) in fields.iter().filter(|(_, wire)| !wire.is_empty()) {
        add(wire, name, format!("<{ty}#{name}>"), type_of(ty, name));
    }
    let cases = oneof_cases(m, ty);
    if cases.is_empty() {
        return out;
    }
    for (group, _) in fields.iter().filter(|(_, wire)| wire.is_empty()) {
        for (name, wire, wrapper) in &cases {
            add(
                wire,
                name,
                format!("<{ty}#{group}>.<{wrapper}#{name}>"),
                type_of(wrapper, name),
            );
        }
    }
    out
}

/// The cases of the oneof groups of a message: (field, field number, wrapper type), sorted by the name of the field.
/// The generated code has a wrapper type `<Message>_<Field>` for each case. The group itself has no number.
fn oneof_cases<'m>(m: &'m Methods, ty: &str) -> Vec<(&'m str, &'m str, &'m str)> {
    let mut out: Vec<_> = m
        .fields
        .range::<str, _>((std::ops::Bound::Excluded(ty), std::ops::Bound::Unbounded))
        .take_while(|(t, _)| t.starts_with(ty))
        .filter_map(|(wrapper, fields)| {
            let name = wrapper[ty.len()..].strip_prefix('_')?;
            let wire = fields.get(name).filter(|w| !w.is_empty())?;
            Some((name, wire.as_str(), wrapper.as_str()))
        })
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn methods(json: &str) -> Methods {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn both_sides_of_a_call_have_the_same_key() {
        let client =
            of_callee("(acme.com/shop/billing/pkg/billing-v1.BillingClient).Charge").unwrap();
        assert_eq!(client, "billing_v1.Billing/Charge");
        assert_eq!(key(&client), key("billing_v1.Billing/Charge"));
        assert_eq!(
            of_callee("pb.Account/Archive").as_deref(),
            Some("pb.Account/Archive")
        );
        assert_eq!(of_callee("(*database/sql.DB).Exec"), None);
    }

    #[test]
    fn the_key_is_the_contract_hash_of_the_frontends() {
        // written by pc-fe for the method GetAccount of a service `pb.Account`
        let known = "h.".to_string() + &"ab".repeat(32) + ".pb.Account/GetAccount";
        assert_eq!(key(&known), "ab".repeat(32));
        assert_eq!(key("pb.Account/GetAccount").len(), 64);
        assert_eq!(
            key("/bank.v1.Account/GetAccount"),
            "/bank.v1.Account/GetAccount"
        );
    }

    #[test]
    fn fields_of_nested_messages_slices_and_oneofs() {
        let m = methods(
            r#"{"fields": {
                "a.Order": {"ID": "1", "Items": "2", "Pay": ""},
                "a.Order_Card": {"Card": "5"},
                "a.Order_Cash": {"Cash": "6"},
                "a.Item": {"Name": "1"}},
               "types": {
                "a.Order": {"ID": "string", "Items": "[]*a.Item", "Pay": "a.isOrder_Pay"},
                "a.Order_Card": {"Card": "string"},
                "a.Order_Cash": {"Cash": "bool"},
                "a.Item": {"Name": "string"}}}"#,
        );
        let got: Vec<_> = fields_of(&m, "a.Order")
            .into_iter()
            .map(|f| (f.wire, f.name, f.rule))
            .collect();
        let want = [
            ("1", "ID", "<a.Order#ID>"),
            ("2", "Items", "<a.Order#Items>"),
            ("2.1", "Items.Name", "<a.Order#Items>.[].<a.Item#Name>"),
            ("5", "Card", "<a.Order#Pay>.<a.Order_Card#Card>"),
            ("6", "Cash", "<a.Order#Pay>.<a.Order_Cash#Cash>"),
        ];
        assert_eq!(
            got,
            want.map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string()))
        );
    }

    #[test]
    fn a_message_inside_of_itself_ends() {
        let m = methods(
            r#"{"fields": {"a.Node": {"Next": "1", "Text": "2"}}, "types": {"a.Node": {"Next": "*a.Node", "Text": "string"}}}"#,
        );
        let names: Vec<_> = fields_of(&m, "a.Node")
            .into_iter()
            .map(|f| f.name)
            .collect();
        assert_eq!(names, ["Next", "Text"]);
    }
}
