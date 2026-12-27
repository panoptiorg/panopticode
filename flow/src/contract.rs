//! The names of contracts, as the facts write them.
//!
//! Both sides of a call between two services have the same text: `/shop.Orders/List` for gRPC,
//! `http:POST /users/{}`, `graphql:Mutation.createUser`, `kafka:orders`. The code of a gRPC client has a function for
//! each method. One function of an HTTP client sends all requests, so the name of such a call ends with the contract:
//! `fetch to http:POST /users/{}`, and with the host when the code says it:
//! `fetch to http:POST /users/{} at orders:8080`.

/// The contracts that the function of the call does not say.
const KINDS: [&str; 3] = ["http", "graphql", "kafka"];
const TO: &str = " to ";
const AT: &str = " at ";

/// `http`, `graphql` or `kafka`. `None`: a gRPC method, a key, or no contract.
pub fn kind(contract: &str) -> Option<&'static str> {
    let starts = |kind: &&str| {
        contract
            .strip_prefix(*kind)
            .is_some_and(|rest| rest.starts_with(':'))
    };
    KINDS.iter().find(|kind| starts(kind)).copied()
}

/// The name of a call of `function` that sends a request of this contract.
pub fn call_name(function: &str, contract: &str) -> String {
    format!("{function}{TO}{contract}")
}

/// The contract of a request, and the host that the code says. An empty host is not known.
pub fn with_host(contract: &str, host: &str) -> String {
    match host {
        "" => contract.to_string(),
        _ => format!("{contract}{AT}{host}"),
    }
}

/// The function and the contract in the name of a call.
pub fn split(name: &str) -> (&str, Option<&str>) {
    for (at, _) in name.match_indices(TO) {
        let contract = &name[at + TO.len()..];
        let contract = match kind(contract) {
            Some("http") => contract.split(AT).next().unwrap_or(contract),
            Some(_) => contract,
            None if contract.starts_with('/') => contract,
            None => continue,
        };
        return (&name[..at], Some(contract));
    }
    (name, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_of_a_call_has_the_function_and_the_contract() {
        for (name, function, contract) in [
            ("fetch to http:GET /a/{}", "fetch", Some("http:GET /a/{}")),
            (
                "(pkg.Stream).Send to /p.S/M",
                "(pkg.Stream).Send",
                Some("/p.S/M"),
            ),
            ("send to kafka:a to b", "send", Some("kafka:a to b")),
            (
                "fetch to http:GET /a/{} at orders:8080",
                "fetch",
                Some("http:GET /a/{}"),
            ),
            ("a to b", "a to b", None),
            ("fetch", "fetch", None),
        ] {
            assert_eq!(split(name), (function, contract), "{name}");
        }
        assert_eq!(kind("https://x"), None);
        assert_eq!(kind("kafka:orders"), Some("kafka"));
    }
}
