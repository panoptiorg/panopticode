//! Finds the routes of the services that an HTTP request goes to.
//!
//! The text of a contract is `http:POST /users/{}` on both sides, but the two texts are often not the same: a client does
//! not know the address of the server before the program runs (`{}/users/{}`), writes a value where the route has a
//! parameter (`/users/me`), or calls a gateway that puts a path before the one of the service.

use std::collections::BTreeSet;

/// With more equally good routes than this, a request goes to none of them: a client that is joined to every
/// `GET /{}/{}` of a system says nothing.
const MOST_ROUTES: usize = 4;

/// A match of the end of an address must have at least this many constant parts in common: `/users` alone does not say
/// that `{}/users` is this service.
const MIN_SUFFIX_LITERALS: usize = 2;

/// A match of a whole address must have at least one. Without it `/api/users` matches `/{owner}/{repo}`, and `/` matches
/// the root of each service.
const MIN_EXACT_LITERALS: usize = 1;

/// The canonical path, as the frontends write it (`testdata/http-canon-vectors.json`). Here it makes a path equal that a
/// frontend did not write in this form.
fn canonical_path(input: &str) -> String {
    let mut s = input;
    // 1. scheme + authority, if literal
    let lower = s.get(..8).unwrap_or(s).to_ascii_lowercase();
    let after_scheme = if lower.starts_with("https://") {
        Some(&s[8..])
    } else if lower.starts_with("http://") {
        Some(&s[7..])
    } else {
        s.strip_prefix("//")
    };
    if let Some(rest) = after_scheme {
        s = match rest.find('/') {
            Some(i) => &rest[i..],
            None => "",
        };
    }
    // 2. query and fragment
    if let Some(i) = s.find(['?', '#']) {
        s = &s[..i];
    }
    // 3.-5. segments, first matching rule wins, nothing after a catch-all
    let mut out: Vec<&str> = Vec::new();
    for seg in s.split('/').filter(|x| !x.is_empty()) {
        let canon = if seg == "{$}" {
            continue; // Go 1.22 "exact match" anchor, not a segment
        } else if seg == "{*}" || seg.starts_with('*') || is_rest_param(seg) {
            "{*}"
        } else if seg.contains(['{', '[']) || seg.starts_with(':') {
            "{}"
        } else {
            seg
        };
        out.push(canon);
        if canon == "{*}" {
            break;
        }
    }
    format!("/{}", out.join("/"))
}

/// `{name...}` (Go 1.22), `[...x]` / `[[...x]]` (Next, SvelteKit).
fn is_rest_param(seg: &str) -> bool {
    (seg.starts_with('{') && seg.ends_with("...}"))
        || (seg.starts_with("[...") && seg.ends_with(']'))
        || (seg.starts_with("[[...") && seg.ends_with("]]"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Seg {
    Lit(String),
    /// `{}`
    Param,
    /// `{*}` — matches whatever is left
    Tail,
}

fn segments(path: &str) -> Vec<Seg> {
    canonical_path(path)
        .split('/')
        .filter(|x| !x.is_empty())
        .map(|x| match x {
            "{}" => Seg::Param,
            "{*}" => Seg::Tail,
            lit => Seg::Lit(lit.to_string()),
        })
        .collect()
}

/// Does `route` match `client` position by position? `Some((n, tail))` = yes,
/// with `n` literal segments in agreement — the evidence a match carries — and
/// `tail` when a `{*}` took the rest.
///
/// A route `{}` takes any client segment. A client `{}` (a value the frontend
/// could not resolve) takes only a route `{}`: a dynamic client segment against
/// a literal route segment is not evidence of anything. `{*}` on either side
/// takes the rest. A bare catch-all (an SPA fallback, a root file server)
/// therefore aligns with everything at 0 literals, which the per-kind
/// minimums in `score` reject.
fn align(route: &[Seg], client: &[Seg]) -> Option<(usize, bool)> {
    let mut lits = 0;
    let mut i = 0;
    loop {
        match (route.get(i), client.get(i)) {
            (None, None) => return Some((lits, false)),
            (Some(Seg::Tail), _) | (_, Some(Seg::Tail)) => return Some((lits, true)),
            (Some(Seg::Param), Some(_)) => {}
            (Some(Seg::Lit(a)), Some(Seg::Lit(b))) if a == b => lits += 1,
            _ => return None,
        }
        i += 1;
    }
}

fn any_method(m: &str) -> bool {
    m.is_empty() || m == "*"
}

/// (compatible, an exact method agreement). Either side `*` / unknown is a
/// wildcard; a route that names the client's method is the more specific one.
fn method_match(route: &str, client: &str) -> (bool, bool) {
    if any_method(route) || any_method(client) {
        (true, false)
    } else {
        let eq = route.eq_ignore_ascii_case(client);
        (eq, eq)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Suffix = 1,
    Exact = 2,
}

/// How well one route matches one client template, compared in order (higher
/// is better): the kind of match; the literal segments that agree; whether
/// every segment matched one for one (`{}` is more specific than a `{*}` that
/// swallowed the same segment, so `/api/users/me` goes to `/api/users/{id}`,
/// not also to `/api/users/{*}`); whether the route names the client's method.
type Score = (Kind, usize, bool, bool);

struct Route {
    contract: String,
    method: String,
    segs: Vec<Seg>,
}

/// The best way `route` matches the client path `client` (`base` leading
/// `{}` segments already counted off), or None.
fn score(route: &Route, method: &str, base: usize, client: &[Seg], least: usize) -> Option<Score> {
    let (ok, exact_method) = method_match(&route.method, method);
    if !ok {
        return None;
    }
    let rest = &client[base..];
    // 1. exact — only a client whose start is known: a leading `{}` is an
    //    unresolved base URL of unknown length, so its segment count says nothing.
    if base == 0 {
        if let Some((l, tail)) = align(&route.segs, rest) {
            if l >= MIN_EXACT_LITERALS {
                return Some((Kind::Exact, l, !tail, exact_method));
            }
        }
    }
    // 2. suffix — the client against a suffix of the route (the base, or a
    //    client-side prefix the frontend could not see, stands for the rest),
    //    or the route against a suffix of the client (an unresolved server
    //    mount prefix, an API gateway's prefix).
    let mut best: Option<(usize, bool)> = None;
    let mut consider = |a: Option<(usize, bool)>| {
        if let Some((l, tail)) = a {
            best = best.max(Some((l, !tail)));
        }
    };
    let from = if base == 0 { 1 } else { 0 };
    for o in from..=route.segs.len() {
        consider(align(&route.segs[o..], rest));
    }
    for o in 1..rest.len() {
        consider(align(&route.segs, &rest[o..]));
    }
    best.filter(|&(l, _)| l >= least)
        .map(|(l, specific)| (Kind::Suffix, l, specific, exact_method))
}

/// The routes that a request can go to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fit {
    /// The contracts of the routes, sorted
    pub contracts: Vec<String>,
    /// What is not known about the address. Empty: the request goes there
    pub open: Vec<Open>,
}

/// Why a match is a guess.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Open {
    /// Only the end of the two addresses is the same
    Start,
    /// The code does not say if the request is a GET, a POST or another one
    Method,
    /// More than one route fits
    Routes,
    /// The code says a host that has the name of no scanned service
    Host,
    /// Only the service that sends the request has the route, and the code does not say the host
    Own,
    /// The code does not say the host, and the name of the setting or of the variable is the name of the service
    Name,
}

impl Open {
    const ALL: [Open; 6] = [
        Open::Start,
        Open::Method,
        Open::Routes,
        Open::Host,
        Open::Own,
        Open::Name,
    ];

    /// The word in the class of a rule.
    pub fn word(self) -> &'static str {
        match self {
            Open::Start => "start",
            Open::Method => "method",
            Open::Routes => "routes",
            Open::Host => "host",
            Open::Own => "own",
            Open::Name => "name",
        }
    }

    pub fn of(word: &str) -> Option<Open> {
        Open::ALL.into_iter().find(|open| open.word() == word)
    }

    /// The guess for a reader. Its first word is the kind of the guess.
    pub fn guess(self, contract: &str) -> String {
        let what = match self {
            Open::Start => "only the end of the address of the request fits to",
            Open::Method => "the method of the request is not known, the address fits to",
            Open::Routes => "the address of the request fits to more than one route, one is",
            Open::Host => "no scanned service has the name of the host, the address fits to",
            Open::Own => "the host is not known, the service that sends the request has itself",
            Open::Name => {
                "only the name of the setting with the host says the service, the address fits to"
            }
        };
        format!("address: {what} {contract}")
    }
}

/// The HTTP routes of the services.
#[derive(Default)]
pub struct Routes(Vec<Route>);

/// `http:POST /users/{}` -> (`POST`, `/users/{}`).
fn method_and_path(contract: &str) -> Option<(&str, &str)> {
    contract.strip_prefix("http:")?.split_once(' ')
}

impl Routes {
    /// Contracts of other kinds are no routes.
    pub fn new<'c>(contracts: impl Iterator<Item = &'c str>) -> Routes {
        let contracts: BTreeSet<&str> = contracts.collect();
        let route = |contract: &&str| {
            let (method, path) = method_and_path(contract)?;
            Some(Route {
                contract: contract.to_string(),
                method: method.to_string(),
                segs: segments(path),
            })
        };
        Routes(contracts.iter().filter_map(route).collect())
    }

    /// The best routes for the contract of a client.
    pub fn fitting(&self, contract: &str) -> Option<Fit> {
        self.fitting_with(contract, MIN_SUFFIX_LITERALS)
    }

    /// The best routes, when something else says the service: then one literal segment is enough.
    pub fn fitting_by_name(&self, contract: &str) -> Option<Fit> {
        let mut fit = self.fitting_with(contract, MIN_EXACT_LITERALS)?;
        fit.open.retain(|open| *open != Open::Start);
        fit.open.push(Open::Name);
        Some(fit)
    }

    fn fitting_with(&self, contract: &str, least: usize) -> Option<Fit> {
        let (method, path) = method_and_path(contract)?;
        let segs = segments(path);
        let base = segs.iter().take_while(|s| **s == Seg::Param).count();
        let scored: Vec<(Score, &Route)> = self
            .0
            .iter()
            .filter_map(|r| score(r, method, base, &segs, least).map(|s| (s, r)))
            .collect();
        let top = scored.iter().map(|(s, _)| *s).max()?;
        let best = scored.into_iter().filter(|(s, _)| *s == top);
        let contracts: Vec<String> = best.map(|(_, r)| r.contract.clone()).collect();
        if contracts.len() > MOST_ROUTES {
            return None;
        }
        let is_open = |open: &Open| match open {
            Open::Start => top.0 == Kind::Suffix,
            Open::Method => any_method(method),
            Open::Routes => contracts.len() > 1,
            Open::Host | Open::Own | Open::Name => false,
        };
        let open = Open::ALL.into_iter().filter(is_open).collect();
        Some(Fit { contracts, open })
    }
}

/// Whose name is in the host of a request.
#[derive(Debug, PartialEq, Eq)]
pub enum Host<'s> {
    /// The code does not say it, or says a name of the machine itself
    Unknown,
    /// The address has no host: the request goes to the server that gave the page
    SameServer,
    /// A part of the host is the name of this service: `orders` in `orders.shop.svc:8080`
    Service(&'s str),
    /// The code does not say the host, but a name for it: `ORDERS_URL`, `ordersApi`. Only this service has the name.
    Named(&'s str),
    Other,
}

/// Words that say nothing about a service: `ORDERS_SERVICE_BASE_URL` and `orders-api` are both `orders`.
const NO_NAME: [&str; 38] = [
    "url", "uri", "api", "host", "hostname", "base", "baseurl", "endpoint", "service", "services",
    "svc", "addr", "address", "http", "https", "public", "private", "internal", "external", "next",
    "vite", "react", "app", "client", "server", "origin", "backend", "root", "path", "prefix",
    "env", "config", "process", "this", "port", "ng", "settings", "options",
];

/// `ORDERS_URL`, `ordersApi`, `config.orders.url`, `orders-service` -> `orders`
fn words(name: &str) -> Vec<String> {
    let mut all = vec![String::new()];
    let mut before = ' ';
    for c in name.chars() {
        if !c.is_ascii_alphanumeric() || (c.is_ascii_uppercase() && before.is_ascii_lowercase()) {
            all.push(String::new());
        }
        if c.is_ascii_alphanumeric() {
            all.last_mut()
                .expect("a list with one word")
                .push(c.to_ascii_lowercase());
        }
        before = c;
    }
    let mut seen = BTreeSet::new();
    all.retain(|word| {
        !word.is_empty() && !NO_NAME.contains(&word.as_str()) && seen.insert(word.clone())
    });
    all
}

impl<'s> Host<'s> {
    pub fn of(host: &str, services: impl Iterator<Item = &'s str>) -> Host<'s> {
        if let Some(name) = host.strip_prefix('{').and_then(|h| h.strip_suffix('}')) {
            // `billing.Settings.OrdersURL` is the orders of billing: the last part that says a name
            let name = (name.rsplit('.').map(words))
                .find(|name| !name.is_empty())
                .unwrap_or_default();
            let mut same = services.filter(|service| !name.is_empty() && words(service) == name);
            return match (same.next(), same.next()) {
                (Some(service), None) => Host::Named(service),
                _ => Host::Unknown,
            };
        }
        if host == "/" {
            return Host::SameServer;
        }
        let name = match host.rsplit_once(':') {
            Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) => name,
            _ => host,
        };
        if matches!(
            name,
            "" | "localhost" | "127.0.0.1" | "0.0.0.0" | "[::1]" | "host.docker.internal"
        ) {
            return Host::Unknown;
        }
        let place = |service: &&str| {
            name.split('.')
                .position(|part| part.eq_ignore_ascii_case(service))
        };
        // `orders.shop.svc` is the service `orders` in the group `shop`, also when a service has the name `shop`
        let named = services.filter_map(|s| Some((place(&s)?, s))).min();
        named.map_or(Host::Other, |(_, service)| Host::Service(service))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_can_have_the_name_of_a_service() {
        let of = |host| Host::of(host, ["shop", "orders", "web-api"].into_iter());
        for host in [
            "orders",
            "orders:8080",
            "orders.shop.svc.cluster.local:80",
            "Orders.acme.test",
        ] {
            assert_eq!(of(host), Host::Service("orders"), "{host}");
        }
        assert_eq!(of("web-api:80"), Host::Service("web-api"));
        assert_eq!(of("api.acme.test"), Host::Other);
        assert_eq!(of("orders-old:80"), Host::Other);
        assert_eq!(of("10.0.0.7:80"), Host::Other);
        assert_eq!(of("/"), Host::SameServer);
        for host in [
            "{ORDERS_URL}",
            "{ordersApi}",
            "{process.env.ORDERS_SERVICE_BASE_URL}",
            "{config.orders.url}",
            "{ordersApi.ORDERS_URL}",
            "{shop.Settings.OrdersURL}",
        ] {
            assert_eq!(of(host), Host::Named("orders"), "{host}");
        }
        assert_eq!(of("{WEB_API}"), Host::Named("web-api"));
        for host in ["{API_URL}", "{SHOP_ORDERS_URL}", "{order}"] {
            assert_eq!(of(host), Host::Unknown, "{host}");
        }
        let two = ["orders", "orders-api"].into_iter();
        assert_eq!(Host::of("{ORDERS_URL}", two), Host::Unknown);
        for host in ["", "localhost:8080", "127.0.0.1", "[::1]:80"] {
            assert_eq!(of(host), Host::Unknown, "{host}");
        }
    }

    /// All vectors that the frontends test against too.
    #[test]
    fn canonical_path_passes_every_shared_vector() {
        let file = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../testdata/http-canon-vectors.json"
        );
        let doc: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        let vectors = doc["vectors"].as_array().unwrap();
        assert!(
            vectors.len() >= 20,
            "the vector file shrank: {}",
            vectors.len()
        );
        for v in vectors {
            let (i, o) = (v["in"].as_str().unwrap(), v["out"].as_str().unwrap());
            assert_eq!(canonical_path(i), o, "canonical_path({i:?})");
            assert_eq!(canonical_path(o), o, "not idempotent on {o:?}");
        }
    }

    /// The routes that the request fits to, and what is open. `-`: none.
    fn fit(routes: &[&str], client: &str) -> String {
        let contracts: Vec<String> = routes.iter().map(|r| format!("http:{r}")).collect();
        let routes = Routes::new(contracts.iter().map(String::as_str));
        match routes.fitting(&format!("http:{client}")) {
            None => "-".to_string(),
            Some(fit) => {
                let open: Vec<&str> = fit.open.iter().map(|o| o.word()).collect();
                let contracts = fit.contracts.join(", ").replace("http:", "");
                format!("{contracts} [{}]", open.join(" "))
            }
        }
    }

    #[test]
    fn exact_prefers_the_literal_route_and_the_named_method() {
        let routes = [
            "GET /api/users/{}",
            "GET /api/users/me",
            "POST /api/users",
            "* /api/users",
        ];
        // a literal route segment is more specific than a route `{}`
        assert_eq!(fit(&routes, "GET /api/users/me"), "GET /api/users/me []");
        // a route that names the method beats the `*` route on the same path
        assert_eq!(fit(&routes, "POST /api/users"), "POST /api/users []");
        assert_eq!(fit(&routes, "PUT /api/users"), "* /api/users []");
        // a client `{}` matches only a route `{}`, never `/api/users/me`
        assert_eq!(
            fit(&routes, "* /api/users/{}"),
            "GET /api/users/{} [method]"
        );
    }

    #[test]
    fn a_method_mismatch_or_a_dynamic_client_segment_is_not_evidence() {
        assert_eq!(fit(&["POST /api/users"], "DELETE /api/users"), "-");
        assert_eq!(fit(&["POST /api/users"], "GET /api/{}"), "-");
    }

    /// `${API}/api/users/${id}`: the leading `{}` is a base of unknown length, so the rest is matched as a suffix of the
    /// route, also of a route below a prefix that the client never shows.
    #[test]
    fn an_unknown_base_matches_by_suffix_and_ties_fan_out() {
        let routes = ["GET /api/users/{}", "GET /v2/api/users/{}"];
        assert_eq!(
            fit(&routes, "GET /{}/api/users/{}"),
            "GET /api/users/{}, GET /v2/api/users/{} [start routes]"
        );
        assert_eq!(
            fit(&routes[..1], "GET /{}/api/users/{}"),
            "GET /api/users/{} [start]"
        );
    }

    #[test]
    fn a_suffix_needs_two_literal_segments() {
        assert_eq!(fit(&["GET /api/users"], "GET /{}/users"), "-");
        // a gateway puts a path before the one of the route
        assert_eq!(
            fit(&["GET /api/users"], "GET /gw/api/users"),
            "GET /api/users [start]"
        );
    }

    /// Exact would outrank every suffix match.
    #[test]
    fn an_exact_match_needs_a_literal_in_agreement() {
        let routes = ["GET /{owner}/{repo}", "GET /v1/api/users", "GET /", "* /"];
        assert_eq!(fit(&routes, "GET /api/users"), "GET /v1/api/users [start]");
        assert_eq!(fit(&routes, "GET /"), "-");
        assert_eq!(fit(&routes, "GET https://api.github.com"), "-");
    }

    #[test]
    fn a_single_param_route_beats_a_catch_all() {
        let routes = ["GET /api/users/{*}", "GET /api/users/{}"];
        assert_eq!(fit(&routes, "GET /api/users/me"), "GET /api/users/{} []");
        // only the catch-all takes two segments
        assert_eq!(
            fit(&routes, "GET /api/users/me/avatar"),
            "GET /api/users/{*} []"
        );
    }

    #[test]
    fn a_catch_all_takes_the_tail_but_not_all_requests() {
        let routes = ["GET /static/{*}", "GET /{*}"];
        assert_eq!(fit(&routes, "GET /static/js/app.js"), "GET /static/{*} []");
        assert_eq!(fit(&routes, "GET /api/orders"), "-");
    }

    #[test]
    fn more_than_four_equal_routes_are_none() {
        let routes: Vec<String> = (1..=5)
            .map(|i| format!("GET /p{i}/api/users/{{}}"))
            .collect();
        let routes: Vec<&str> = routes.iter().map(String::as_str).collect();
        assert_eq!(fit(&routes, "GET /{}/api/users/{}"), "-");
        assert!(fit(&routes[1..], "GET /{}/api/users/{}").ends_with("[start routes]"));
    }

    #[test]
    fn other_contracts_are_no_routes() {
        let routes = Routes::new(["/p.S/M", "graphql:Query.a", "kafka:b"].into_iter());
        assert!(routes.0.is_empty());
        assert_eq!(routes.fitting("kafka:b"), None);
    }
}
